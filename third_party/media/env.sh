# Sourced before changing directory. Only use the tools in Bazel's input tree.
export PATH="$PWD/$1/bin:$PATH"
export PYTHONPATH="$PWD/$1/python" PYTHONNOUSERSITE=1 PYTHONDONTWRITEBYTECODE=1
export CC=cc CXX=c++ CCACHE_DISABLE=1
dest="$PWD/$2"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

relocate_pc() {
    for pc in "$dest"/lib/pkgconfig/*.pc; do
        sed -e 's|^prefix=.*|prefix=${pcfiledir}/../..|' \
            -e 's|^libdir=.*|libdir=${prefix}/lib|' \
            -e 's|^includedir=.*|includedir=${prefix}/include|' "$pc" > "$pc.tmp"
        mv "$pc.tmp" "$pc"
    done
}
