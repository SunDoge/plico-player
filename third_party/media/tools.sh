set -euo pipefail
dest="$PWD/$1"
mkdir -p "$dest/bin" "$dest/python"
tar xf "$2" --strip-components=1 -C "$dest/python" meson-1.9.2/mesonbuild meson-1.9.2/meson.py
tar xf "$3" --strip-components=2 -C "$dest/python" jinja2-3.1.6/src/jinja2
tar xf "$4" --strip-components=2 -C "$dest/python" markupsafe-3.0.3/src/markupsafe
cat > "$dest/bin/meson" <<'SCRIPT'
#!/bin/bash
exec python3 "$(dirname "$0")/../python/meson.py" "$@"
SCRIPT
unzip -q "$5" ninja -d "$dest/bin"
chmod +x "$dest/bin/"*
if [[ $# == 6 ]]; then
    unzip -p "$6" 'pkg-*.tar.zst' | zstd -dq | tar xf - -C "$dest" bin/nasm
fi
