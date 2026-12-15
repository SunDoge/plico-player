"""Build and verify a relocatable Linux player via Bazel or Anvix."""

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

from player_package import build, notices, output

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


def prepare(binary, root, patchelf, archives):
    sdk = {p.parent.name: p for p in map(Path, os.environ["PLAYER_LIB_DIR"].split(":"))}
    exe, bundled = stage(binary, root, sdk, patchelf)
    return finish(exe, root, bundled, archives, sdk)


def finish(exe, root, bundled, archives, sdk):
    for asset in ("desktop.py", "plico-player.svg"):
        shutil.copyfile(Path("apps/player/linux") / asset, root / asset)
    verify(exe, bundled)
    notices(root, bundled, archives, sdk)
    return bundled


def main():
    if sys.platform != "linux":
        raise SystemExit("The portable archive currently targets native Linux builds")
    manifest = tomllib.loads(Path("apps/player/Cargo.toml").read_text())
    if sys.argv[1:2] == ["--stage"]:
        _, _, marker, version, runtime, *archives = sys.argv
        if manifest["package"]["version"] != version:
            raise SystemExit("Update the package version in BUILD.ts")
        root = Path(marker).parent
        shutil.copytree(
            Path(runtime).parent, root, dirs_exist_ok=True, ignore=shutil.ignore_patterns(".ready")
        )
        report = json.loads((root / "libraries.json").read_text())
        bundled = {
            lib["name"]: lib["name"].partition(".so")[0]
            for lib in report["libraries"] if lib["kind"] == "bundled"
        }
        sdk = {p.parent.name: p for p in map(Path, os.environ["PLAYER_LIB_DIR"].split(":"))}
        finish(root / report["binary"], root, bundled, archives, sdk)
        Path(marker).touch()
        return
    binary = build()
    name = f"plico-player-{manifest['package']['version']}-linux-{platform.machine()}"
    dist = Path(os.environ.get("PLICO_PLAYER_DIST_DIR", "target/dist")).resolve()
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dist, prefix="stage ") as tmp:
        root = Path(tmp) / name
        bundled = prepare(binary, root, sys.argv[1], sys.argv[2:])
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
