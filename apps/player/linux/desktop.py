"""Register the extracted Linux bundle in the current user's Open With menu."""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MARKER = "X-Plico-Portable=true"
TYPES = (
    "video/mp4", "video/x-matroska", "video/webm", "video/quicktime",
    "video/x-msvideo", "video/mpeg", "video/mp2t", "video/ogg", "video/x-flv",
    "video/x-ms-wmv", "video/3gpp", "audio/mpeg", "audio/mp4", "audio/flac",
    "audio/x-wav", "audio/ogg", "audio/x-matroska", "audio/aac", "audio/x-aiff",
    "audio/x-ms-wma", "audio/x-mpegurl", "application/vnd.apple.mpegurl",
)


def entry():
    binary = ROOT / "bin/plico-player"
    icon = ROOT / "plico-player.svg"
    if not binary.is_file() or not os.access(binary, os.X_OK) or not icon.is_file():
        raise SystemExit("Run desktop.py inside the extracted Plico Player bundle")
    if not str(ROOT).isprintable():
        raise SystemExit("Move the bundle to a path without control characters")
    # Quote one Exec argument, then escape the desktop string itself.
    quoted = "".join("\\" + c if c in '\\"$`' else c for c in str(binary))
    command = quoted.replace("\\", "\\\\").replace("%", "%%")
    # GIO tests the executable path before expanding %% field codes.
    prefix = "/usr/bin/env " if "%" in command else ""
    image = str(icon).replace("\\", "\\\\")
    return f"""[Desktop Entry]
Type=Application
Name=Plico Player
GenericName=Media Player
GenericName[zh_CN]=媒体播放器
Exec={prefix}"{command}" --reuse %F
Actions=NewWindow;Enqueue;
Icon={image}
Terminal=false
StartupWMClass=plico-player
Categories=AudioVideo;Player;
MimeType={';'.join(TYPES)};
{MARKER}

[Desktop Action NewWindow]
Name=New Window
Name[zh_CN]=新建窗口
Exec={prefix}"{command}" %F

[Desktop Action Enqueue]
Name=Add to Playlist
Name[zh_CN]=添加到播放列表
Exec={prefix}"{command}" --enqueue %F
"""


def main():
    if sys.argv[1:] not in (["install"], ["remove"]):
        raise SystemExit("Usage: python3 desktop.py install|remove")
    data = Path(os.environ.get("XDG_DATA_HOME", ""))
    if not data.is_absolute():
        data = Path.home() / ".local/share"
    directory = data / "applications"
    target = directory / "plico-player.desktop"
    if target.is_symlink() or (target.exists() and MARKER not in target.read_text().splitlines()):
        raise SystemExit(f"Refusing to change unrelated launcher: {target}")
    if sys.argv[1] == "install":
        content = entry()
        directory.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=directory, mode="w", encoding="utf-8", delete=False) as f:
            f.write(content)
        os.replace(f.name, target)
    elif target.exists():
        if target.read_text() != entry():
            raise SystemExit("Launcher belongs to another bundle or was edited")
        target.unlink()
    else:
        return
    if shutil.which("update-desktop-database"):
        subprocess.run(["update-desktop-database", directory], check=True)
    print(f"{sys.argv[1]}: {target}")


if __name__ == "__main__":
    main()
