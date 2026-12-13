set -euo pipefail
dest="$PWD/$1"
shift
# Each archive is pinned in MODULE.bazel. Preserve the libraries' relative
# loader paths and keep their upstream notices with the SDK for packaging.
for archive in "$@"; do
    unzip -p "$archive" 'pkg-*.tar.zst' | zstd -dq | tar xf - -C "$dest"
    package=$(unzip -Z1 "$archive" | sed -n 's/^info-\(.*\)\.tar\.zst$/\1/p')
    mkdir -p "$dest/licenses/$package"
    unzip -p "$archive" 'info-*.tar.zst' | zstd -dq | tar xf - -C "$dest/licenses/$package" info/licenses
done
sed 's|^prefix=.*|prefix=${pcfiledir}/../..|' "$dest/lib/pkgconfig/shaderc.pc" > "$dest/shaderc.pc"
mv "$dest/shaderc.pc" "$dest/lib/pkgconfig/"
