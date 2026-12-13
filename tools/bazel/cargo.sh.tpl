#!/usr/bin/env bash
set -euo pipefail

# Resolve before changing directories. Keep these paths out of the parent shell.
runfiles="${RUNFILES_DIR:-$0.runfiles}/@WORKSPACE@"
libs=""
pc=""
for sdk in @SDK_PATHS@; do
    lib=$(realpath -e "$runfiles/$sdk/lib")
    libs="${libs:+$libs:}$lib"
    pc="${pc:+$pc:}$lib/pkgconfig"
done
# libass is pinned in the Pixi tools environment.
export PLAYER_LIB_DIR="$libs${CONDA_PREFIX:+:$CONDA_PREFIX/lib}"
export PKG_CONFIG_PATH="$pc${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LD_LIBRARY_PATH="$libs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cd "$BUILD_WORKSPACE_DIRECTORY"
exec @COMMAND@ "$@"
