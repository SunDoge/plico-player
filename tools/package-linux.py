"""Build and verify a relocatable Linux player via Bazel or Anvix."""

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

# Only the private media stack travels with the executable. In particular,
# never copy the build host's Vulkan loader, graphics drivers, libc or ALSA.
MEDIA = {
    "libplacebo": "placebo-sdk",
    "libavcodec": "ffmpeg-sdk",
    "libavformat": "ffmpeg-sdk",
    "libavutil": "ffmpeg-sdk",
    "libavfilter": "ffmpeg-sdk",
    "libswscale": "ffmpeg-sdk",
    "libswresample": "ffmpeg-sdk",
    "libass": "ass-sdk",
    "libshaderc": "shaderc-sdk",
    "libglslang": "shaderc-sdk",
    "libSPIRV-Tools": "shaderc-sdk",
    "libSPIRV-Tools-opt": "shaderc-sdk",
}


def output(*args, env=None):
    return subprocess.check_output(args, text=True, env=env).strip()


def build():
    # Respect a custom Cargo target directory and get the artifact we just built.
    records = output(
        "cargo",
        "build",
        "--locked",
        "--release",
        "-p",
        "plico-player",
        "--message-format=json-render-diagnostics",
    )
    for line in records.splitlines():
        record = json.loads(line)
        if record.get("executable") and record["target"]["name"] == "plico-player":
            return Path(record["executable"])
    raise SystemExit("Cargo produced no player executable")


def stage(binary, root, sdk, patchelf):
    exe = root / "bin" / "plico-player"
    lib = root / "lib"
    exe.parent.mkdir(parents=True)
    lib.mkdir()
    shutil.copyfile(binary, exe)
    exe.chmod(0o755)
    pending = [exe]
    bundled = {}
    while pending:
        path = pending.pop()
        for name in output(patchelf, "--print-needed", path).splitlines():
            if "/" in name:
                raise SystemExit(f"Unexpected dependency path: {name}")
            key = name.partition(".so")[0]
            if name in bundled or key not in MEDIA:
                continue
            directory = sdk[MEDIA[key]]
            dest = lib / name
            shutil.copyfile(directory / name, dest)
            dest.chmod(0o755)
            bundled[name] = key
            pending.append(dest)
        # DT_RUNPATH is not inherited by transitive dependencies.
        rpath = "$ORIGIN/../lib" if path == exe else "$ORIGIN"
        subprocess.run([patchelf, "--set-rpath", rpath, path], check=True)
    missing = MEDIA.keys() - set(bundled.values())
    if missing:
        raise SystemExit(f"Missing media dependencies: {sorted(missing)}")
    return exe, bundled


def notices(root, bundled, archives, sdk):
    licenses = root / "licenses"
    # Bazel output directories are read-only. Copy just the notices so the
    # archive can also accept the source packages' licenses below.
    shader_notices = sdk["shaderc-sdk"].parent / "licenses"
    for notice in shader_notices.rglob("*"):
        if notice.is_file():
            dest = licenses / notice.relative_to(shader_notices)
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(notice, dest)
    for file in ["LICENSE", "README.md", "MODULE.bazel", "Cargo.lock"]:
        shutil.copyfile(file, root / file)
    # Only read regular license files from the checksum-pinned sources.
    for archive in archives:
        with tarfile.open(archive, "r|*") as source:
            for member in source:
                parts = Path(member.name).parts
                if (
                    not member.isfile()
                    or len(parts) < 2
                    or ".." in parts
                    or "/" in parts
                ):
                    continue
                if not parts[1].startswith(("LICENSE", "NOTICE", "COPYING")):
                    continue
                dest = licenses.joinpath(*parts)
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(source.extractfile(member).read())
    (root / "media.json").write_text(
        json.dumps({"libraries": bundled}, sort_keys=True, indent=2) + "\n"
    )


def verify(exe, bundled):
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
    report = output("ldd", "-r", exe, env=env)
    if "not found" in report or "undefined symbol" in report:
        raise SystemExit(report)
    for name in bundled:
        expected = exe.parent.parent / "lib" / name
        resolved = next(
            (
                line.split(" => ", 1)[1].rsplit(" (", 1)[0]
                for line in report.splitlines()
                if line.strip().startswith(name + " => ")
            ),
            "",
        )
        if Path(resolved).resolve() != expected:
            raise SystemExit(f"{name} resolved to {resolved!r}, expected {expected}")
    output(exe, "--help", env=env)
    host = set()
    for line in report.splitlines():
        name, sep, location = line.strip().partition(" => ")
        if not sep or name in bundled:
            continue
        path = Path(location.rsplit(" (", 1)[0]).resolve()
        if not any(
            path.is_relative_to(d) for d in ("/usr/lib", "/lib", "/lib64", "/usr/lib64")
        ):
            raise SystemExit(f"Unexpected non-system library: {name} at {path}")
        host.add(name)
    (exe.parent.parent / "host-libraries.txt").write_text(
        "".join(f"{name}\n" for name in sorted(host))
    )


def main():
    if sys.platform != "linux":
        raise SystemExit("The portable archive currently targets native Linux builds")
    binary = build()
    manifest = tomllib.loads(Path("apps/player/Cargo.toml").read_text())
    name = f"plico-player-{manifest['package']['version']}-linux-{platform.machine()}"
    dist = Path(os.environ.get("PLICO_PLAYER_DIST_DIR", "target/dist")).resolve()
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dist, prefix="stage ") as tmp:
        root = Path(tmp) / name
        sdk = {p.parent.name: p for p in map(Path, os.environ["PLAYER_LIB_DIR"].split(":"))}
        exe, bundled = stage(binary, root, sdk, sys.argv[1])
        for asset in ("desktop.py", "plico-player.svg"):
            shutil.copyfile(Path("apps/player/linux") / asset, root / asset)
        verify(exe, bundled)
        notices(root, bundled, sys.argv[2:], sdk)
        archive = Path(tmp) / f"{name}.tar.xz"
        subprocess.run(
            [
                "tar",
                "--sort=name",
                "--mtime=@0",
                "--owner=0",
                "--group=0",
                "--numeric-owner",
                "-C",
                tmp,
                "-cJf",
                archive,
                name,
            ],
            check=True,
        )
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        artifact = archive.replace(dist / archive.name)
        artifact.with_suffix(".xz.sha256").write_text(f"{digest}  {artifact.name}\n")
        print(
            f"{artifact} ({artifact.stat().st_size / 2**20:.1f} MiB, {len(bundled)} libraries)"
        )


if __name__ == "__main__":
    main()
