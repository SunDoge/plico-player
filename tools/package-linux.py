"""Build and verify a relocatable Linux player via bazel run //:package."""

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
}
PIXI = {
    "libass": "libass",
    "libiconv": "libiconv",
    "libshaderc": "shaderc",
    "libglslang": "glslang",
    "libSPIRV-Tools": "spirv-tools",
    "libSPIRV-Tools-opt": "spirv-tools",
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


def stage(binary, root, prefix):
    sdk = {p.parent.name: p for p in map(Path, os.environ["PLAYER_LIB_DIR"].split(":"))}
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
        for name in output("patchelf", "--print-needed", path).splitlines():
            if "/" in name:
                raise SystemExit(f"Unexpected dependency path: {name}")
            key = name.partition(".so")[0]
            if name in bundled or key not in MEDIA and key not in PIXI:
                continue
            directory = sdk[MEDIA[key]] if key in MEDIA else prefix / "lib"
            dest = lib / name
            shutil.copyfile(directory / name, dest)
            dest.chmod(0o755)
            bundled[name] = key
            pending.append(dest)
        # DT_RUNPATH is not inherited by transitive dependencies.
        rpath = "$ORIGIN/../lib" if path == exe else "$ORIGIN"
        subprocess.run(["patchelf", "--set-rpath", rpath, path], check=True)
    missing = (MEDIA.keys() | {"libass", "libshaderc"}) - set(bundled.values())
    if missing:
        raise SystemExit(f"Missing media dependencies: {sorted(missing)}")
    return exe, bundled


def notices(root, prefix, bundled, archives):
    licenses = root / "licenses"
    licenses.mkdir()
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
    packages = {}
    for package in sorted({PIXI[k] for k in bundled.values() if k in PIXI}):
        (metadata,) = (prefix / "conda-meta").glob(f"{package}-[0-9]*.json")
        info = json.loads(metadata.read_text())
        cache = Path(info["extracted_package_dir"]) / "info" / "licenses"
        if not cache.is_dir():
            raise SystemExit(
                f"Restore the Pixi package cache for {package} before packaging"
            )
        shutil.copytree(cache, licenses / package)
        packages[package] = {
            k: info[k] for k in ("version", "license", "url", "sha256")
        }
    (root / "media.json").write_text(
        json.dumps(
            {
                "libraries": bundled,
                "pixi": packages,
            },
            sort_keys=True,
            indent=2,
        )
        + "\n"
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
    prefix = Path(os.environ["CONDA_PREFIX"])
    manifest = tomllib.loads(Path("apps/player/Cargo.toml").read_text())
    name = f"plico-player-{manifest['package']['version']}-linux-{platform.machine()}"
    dist = Path("target/dist").resolve()
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dist, prefix="stage ") as tmp:
        root = Path(tmp) / name
        exe, bundled = stage(binary, root, prefix)
        for asset in ("desktop.py", "plico-player.svg"):
            shutil.copyfile(Path("apps/player/linux") / asset, root / asset)
        verify(exe, bundled)
        notices(root, prefix, bundled, sys.argv[1:])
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
