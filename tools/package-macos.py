"""Build a local, relocatable, ad-hoc signed Plico Player.app."""

import json
import os
import platform
import plistlib
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

from player_package import build, notices, output

NAME = "Plico Player"
BINARY = "plico-player"
SYSTEM = ("/usr/lib/", "/System/Library/")


def run(*args):
    subprocess.run(args, check=True)


def info(version):
    return {
        "CFBundleName": NAME,
        "CFBundleIdentifier": "dev.naiwa.PlicoPlayer",
        "CFBundleExecutable": BINARY,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "CFBundleIconFile": "Player.icns",
        "LSMinimumSystemVersion": "14.0",
        "NSHighResolutionCapable": True,
        "CFBundleDocumentTypes": [
            {
                "CFBundleTypeName": name,
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
                "CFBundleTypeExtensions": extensions.split(),
            }
            for name, extensions in [
                ("Movie", "mp4 mov mkv webm avi m4v mpg mpeg ts m2ts flv ogv"),
                ("Audio", "mp3 m4a aac flac wav opus oga ogg aiff alac"),
                ("Playlist", "m3u m3u8 pls"),
            ]
        ],
    }


def load_paths(binary):
    # Read load commands instead of otool -L, which includes the dylib's own ID.
    command = None
    for line in output("otool", "-arch", platform.machine(), "-l", binary).splitlines():
        key, _, value = line.strip().partition(" ")
        if key == "cmd":
            command = value
        elif (key == "path" and command == "LC_RPATH") or (
            key == "name" and command in {
                "LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB",
                "LC_LOAD_UPWARD_DYLIB",
            }
        ):
            yield command, value.rsplit(" (offset ", 1)[0]


def resolve(name, source, search):
    leaf = Path(name).name
    if not leaf.endswith(".dylib"):
        raise ValueError(f"Unsupported private dependency {name} from {source}")
    locations = [Path(name), source.parent / leaf, *(d / leaf for d in search)]
    for candidate in locations:
        if candidate.is_absolute() and candidate.is_file():
            return candidate
    raise FileNotFoundError(f"Cannot resolve {name} from {source}")


def relocate(binary, driver, contents, search):
    exe = contents / "MacOS" / BINARY
    frameworks = contents / "Frameworks"
    frameworks.mkdir()
    exe.parent.mkdir()
    pending = [(binary, exe), (driver, frameworks / driver.name)]
    copied = {}
    while pending:
        source, dest = pending.pop()
        if dest in copied:
            if not copied[dest].samefile(source):
                raise ValueError(f"Conflicting sources for {dest}: {source}, {copied[dest]}")
            continue
        copied[dest] = source
        shutil.copyfile(source, dest)
        dest.chmod(0o755)
        changes = []
        if dest != exe:
            changes.extend(["-id", "@rpath/" + dest.name])
        for cmd, value in load_paths(source):
            if cmd == "LC_RPATH":
                changes.extend(["-delete_rpath", value])
            elif not value.startswith(SYSTEM):
                dependency = resolve(value, source, search)
                target = frameworks / dependency.name
                pending.append((dependency, target))
                relative = os.path.relpath(target, dest.parent)
                changes.extend(["-change", value, "@loader_path/" + relative])
        if changes:
            run("install_name_tool", *changes, dest)
    for dest in copied:
        for cmd, value in load_paths(dest):
            if cmd == "LC_RPATH":
                raise ValueError(f"Unexpected rpath in {dest}: {value}")
            if value.startswith(SYSTEM):
                continue
            local = dest.parent / value.removeprefix("@loader_path/")
            if (
                not value.startswith("@loader_path/")
                or local.resolve().parent != frameworks.resolve()
                or not local.is_file()
            ):
                raise ValueError(f"Unresolved reference in {dest}: {value}")
    return exe, {path.name: path.name for path in copied if path != exe}


def bundle_driver(manifest, contents):
    data = json.loads(manifest.read_text())
    library = manifest.parent / data["ICD"]["library_path"]
    if not library.is_file():
        library = manifest.parents[3] / "lib" / library.name
    if not library.is_file():
        raise FileNotFoundError(library)
    directory = contents / "Resources/vulkan/icd.d"
    directory.mkdir(parents=True)
    target = contents / "Frameworks" / library.name
    data["ICD"]["library_path"] = os.path.relpath(target, directory)
    (directory / "MoltenVK_icd.json").write_text(json.dumps(data, indent=2))
    return library


def icon(resources, scratch):
    icons = scratch / "Player.iconset"
    icons.mkdir()
    run("swift", "tools/icon-macos.swift", "apps/player/linux/plico-player.svg", icons)
    run("iconutil", "-c", "icns", icons, "-o", resources / "Player.icns")


def main():
    if sys.platform != "darwin":
        raise SystemExit("Build the macOS application on a Mac")
    archives = sys.argv[1:]
    version = tomllib.loads(Path("apps/player/Cargo.toml").read_text())["package"]["version"]
    marker = None
    if archives[:1] == ["--stage"]:
        _, path, expected, executable, *archives = archives
        if version != expected:
            raise SystemExit("Update the package version in BUILD.ts")
        marker = Path(path)
        binary = Path(executable).resolve()
    else:
        debug = archives[-1:] == ["--debug"]
        if debug:
            archives.pop()
        binary = build(release=not debug)
    sdk = {p.parent.name: p for p in map(Path, os.environ["PLAYER_LIB_DIR"].split(":"))}
    brew = Path(output("brew", "--prefix"))
    manifest = Path(output("brew", "--prefix", "molten-vk")) / "etc/vulkan/icd.d/MoltenVK_icd.json"
    dist = marker.parent if marker else Path("target/dist").resolve()
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dist) as tmp:
        app = Path(tmp) / (NAME + ".app")
        contents = app / "Contents"
        resources = contents / "Resources"
        resources.mkdir(parents=True)
        (contents / "Info.plist").write_bytes(plistlib.dumps(info(version)))
        driver = bundle_driver(manifest, contents)
        exe, bundled = relocate(binary, driver, contents, [*sdk.values(), brew / "lib"])
        notices(resources, bundled, archives, sdk)
        icon(resources, Path(tmp))
        for path in (contents / "Frameworks").iterdir():
            run("codesign", "--force", "--sign", "-", path)
        run("codesign", "--force", "--sign", "-", app)
        run("codesign", "--verify", "--deep", "--strict", app)
        # Exercise dyld without the SDK, Homebrew or any Vulkan overrides.
        output(exe, "--help", env={"PATH": "/usr/bin:/bin", "HOME": tmp})
        if marker:
            app.rename(dist / app.name)
            marker.touch()
            return
        archive = Path(tmp) / f"plico-player-{version}-macos-{platform.machine()}.zip"
        run("ditto", "-c", "-k", "--keepParent", app, archive)
        print(archive.replace(dist / archive.name))


if __name__ == "__main__":
    main()
