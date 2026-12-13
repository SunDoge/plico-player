set -euo pipefail
source "$3" "$4" "$1"
tar xf "$2" --strip-components=1 -C "$work"
cd "$work"

meson setup build --prefix=/ --libdir=lib --buildtype=release \
    --default-library=static -Db_staticpic=true -Denable_tests=false \
    -Denable_tools=false -Denable_docs=false
meson install -C build --destdir "$dest"
relocate_pc
