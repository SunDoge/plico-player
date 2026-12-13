"""Shared Cargo build and source notices for desktop packages."""

import json
import shutil
import subprocess
import tarfile
from pathlib import Path


def output(*args, env=None):
    return subprocess.check_output(args, text=True, env=env).strip()


def build(release=True):
    # Respect a custom Cargo target directory and get the artifact we just built.
    records = output(
        "cargo",
        "build",
        "--locked",
        *(["--release"] if release else []),
        "-p",
        "plico-player",
        "--message-format=json-render-diagnostics",
    )
    for line in records.splitlines():
        record = json.loads(line)
        if record.get("executable") and record["target"]["name"] == "plico-player":
            return Path(record["executable"])
    raise SystemExit("Cargo produced no player executable")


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
    shutil.copyfile("apps/player/shaders/anime4k/LICENSE", licenses / "Anime4K-MIT.txt")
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
