#!/usr/bin/env bash
# Exercise real Mach-O load commands with LLVM on Linux or Xcode on macOS.
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
arch=$(uname -m)
if [[ $(uname) == Linux ]]; then
    llvm=${LLVM_BIN:-/usr/lib/llvm-19/bin}
    ln -s "$llvm/llvm-otool" "$tmp/otool"
    ln -s "$llvm/llvm-install-name-tool" "$tmp/install_name_tool"
    export PATH="$tmp:$llvm:$PATH"
    [[ $arch != aarch64 ]] || arch=arm64
fi
ld=(ld64.lld)
if [[ $(uname) == Darwin ]]; then ld=(xcrun ld -syslibroot "$(xcrun --show-sdk-path)" -lSystem); fi
ld+=(-arch "$arch" -platform_version macos 14.0 14.0 -headerpad_max_install_names)
sdk="$tmp/Mock Build SDK"
mkdir -p "$sdk"
echo 'int main(void) { return 0; }' | clang -target "$arch-apple-macos14" -x c -c -o "$tmp/object.o" -
"${ld[@]}" -dylib -install_name "$sdk/driver.dylib" -o "$sdk/driver.dylib" "$tmp/object.o"
"${ld[@]}" -dylib -install_name @rpath/filter.dylib -o "$sdk/filter.dylib" \
    -needed_library "$sdk/driver.dylib" "$tmp/object.o"
"${ld[@]}" -o "$tmp/player" -rpath "$sdk" -needed_library "$sdk/filter.dylib" "$tmp/object.o"
python3 - "$tmp" <<'PY'
import json, runpy, sys
from pathlib import Path
sys.path.insert(0, "tools")
package = runpy.run_path("tools/package-macos.py")
tmp = Path(sys.argv[1])
sdk = tmp / "Mock Build SDK"
contents = tmp / "Player.app/Contents"
contents.mkdir(parents=True)
manifest = tmp / "icd.json"
manifest.write_text(json.dumps({"ICD":{"library_path": str(sdk / "driver.dylib")}}))
driver = package["bundle_driver"](manifest, contents)
exe, libs = package["relocate"](tmp / "player", driver, contents, [sdk])
assert sorted(libs) == ["driver.dylib", "filter.dylib"]
sdk.rename(tmp / "unavailable")
new = contents.rename(tmp / "Moved bundle")
paths = package["load_paths"]
private = lambda path: [item for item in paths(path) if not item[1].startswith(package["SYSTEM"])]
assert private(new / "MacOS/plico-player") == [
    ("LC_LOAD_DYLIB", "@loader_path/../Frameworks/filter.dylib")
]
assert private(new / "Frameworks/filter.dylib") == [
    ("LC_LOAD_DYLIB", "@loader_path/driver.dylib")
]
icd = new / "Resources/vulkan/icd.d/MoltenVK_icd.json"
assert (icd.parent / json.loads(icd.read_text())["ICD"]["library_path"]).samefile(new / "Frameworks/driver.dylib")
print("Relocated Mach-O executable, transitive dylibs and driver manifest passed")
PY
