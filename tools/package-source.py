"""Snapshot the player and pinned Plico sources without requiring a public Git ref."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


def cargo(*args):
    return subprocess.check_output(["cargo", *args], text=True)


def include_framework(root, scratch):
    meta = json.loads(cargo("metadata", "--locked", "--format-version", "1"))
    manifest = tomllib.loads(Path("apps/player/Cargo.toml").read_text())
    dep = manifest["dependencies"]["plico"]
    source = f"git+{dep['git']}?rev={dep['rev']}"
    packages = [p for p in meta["packages"] if p["source"] == f"{source}#{dep['rev']}"]
    if not packages:
        raise SystemExit("Expected Plico to be pinned to a full Git revision")

    # Cargo expands workspace inheritance and generates per-file checksums.
    # Only retain the Plico source. Registry crates still use Cargo.lock.
    with tempfile.TemporaryFile(mode="w+") as log:
        result = subprocess.run(
            ["cargo", "vendor", "--locked", "--respect-source-config", scratch / "vendor"],
            stdout=log, stderr=subprocess.STDOUT,
        )
        if result.returncode:
            log.seek(0)
            raise SystemExit(log.read())
    framework = root / "framework"
    framework.mkdir()
    for package in packages:
        name = package["name"]
        (scratch / "vendor" / name).rename(framework / name)

    checkout = Path(packages[0]["manifest_path"]).parents[2]
    shutil.copyfile(checkout / "LICENSE", framework / "LICENSE")
    shutil.copytree(checkout / "licenses", framework / "licenses")
    with (root / ".cargo/config.toml").open("a") as config:
        config.write(f'''
[source."{source}"]
git = "{dep['git']}"
rev = "{dep['rev']}"
replace-with = "bundled-plico"

[source.bundled-plico]
directory = "framework"
''')
    with (root / ".bazelignore").open("a") as ignore:
        ignore.write("\nframework\n")
    subprocess.run(["cargo", "metadata", "--locked", "--offline", "--format-version", "1"],
                   cwd=root, check=True, stdout=subprocess.DEVNULL)


def main():
    version = tomllib.loads(Path("apps/player/Cargo.toml").read_text())["package"]["version"]
    name = f"plico-player-{version}-source"
    dist = Path("target/source").resolve()
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dist) as tmp:
        scratch = Path(tmp)
        root = scratch / name
        root.mkdir()
        # Use the index as an allowlist. Only include checked-in or staged files.
        paths = subprocess.check_output(["git", "ls-files", "-z"]).split(b"\0")
        for raw in filter(None, paths):
            path = Path(raw.decode())
            if path.is_symlink() or not path.is_file():
                raise SystemExit(f"Stage deletions and check for symlinks: {path}")
            (root / path.parent).mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, root / path)
        include_framework(root, scratch)
        archive = scratch / f"{name}.tar.xz"
        subprocess.run(
            ["tar", "--sort=name", "--mtime=@0", "--owner=0", "--group=0",
             "--numeric-owner", "-C", scratch, "-cJf", archive, name],
            check=True,
        )
        artifact = archive.replace(dist / archive.name)
        digest = hashlib.sha256(artifact.read_bytes()).hexdigest()
        artifact.with_suffix(".xz.sha256").write_text(f"{digest}  {artifact.name}\n")
        print(artifact)


if __name__ == "__main__":
    main()
