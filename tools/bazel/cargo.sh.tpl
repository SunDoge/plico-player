#!/usr/bin/env bash
set -euo pipefail

# Resolve before changing directories. Keep these paths out of the parent shell.
runfiles="${RUNFILES_DIR:-$0.runfiles}/@WORKSPACE@"
libs=""
pc=""
for sdk in @SDK_PATHS@; do
    lib=$(cd "$runfiles/$sdk/lib" && pwd -P)
    libs="${libs:+$libs:}$lib"
    pc="${pc:+$pc:}$lib/pkgconfig"
done
export PLAYER_LIB_DIR="$libs"
export PKG_CONFIG_PATH="$pc${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
if [[ $(uname) == Darwin ]]; then
    export DYLD_LIBRARY_PATH="$libs${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
else
    export LD_LIBRARY_PATH="$libs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
cd "$BUILD_WORKSPACE_DIRECTORY"
exec @COMMAND@ "$@"
