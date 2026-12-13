set -euo pipefail
source "$3" "$4" "$1"
tar xf "$2" --strip-components=1 -C "$work"
cd "$work"
provider=fontconfig
if [[ $(uname) == Darwin ]]; then provider=coretext; fi
meson setup build --prefix=/ --libdir=lib --buildtype=release --default-library=shared --wrap-mode=nodownload \
    -Dauto_features=disabled -D"$provider"=enabled -Dasm=auto -Dlibunibreak=enabled
meson install -C build --destdir "$dest"
relocate_pc
