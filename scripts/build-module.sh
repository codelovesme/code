#!/usr/bin/env bash
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
# Builds one native module the way a release publishes it:
#
#   scripts/build-module.sh <module> [out-dir]   (default dist/)
#
# into <out-dir>/<module>-<platform>.so, stripped, <platform> being this
# machine's (scripts/module-platform.sh: linux-x86_64, linux-arm64,
# macos-arm64, windows-x86_64, windows-arm64). The file is a `.so` by name on
# every platform — a macOS dylib and a Windows DLL included — since
# `link "x.so"` and `code install` name it so. Each
# link of a module loads its own copy of the whole file into memory
# (runtime.c `module_image`), so the file's size is paid once per link:
# mongodb was 12.5 MB, 9.3 MB stripped, and the live host held 16 copies
# (ticket 176). Stripping drops the debug information and the static symbol
# table; the dynamic symbols the loader looks up stay.
#
# scripts/module-hashes.sh fingerprints this file too: a change here is a
# change to every module's artifact.
set -euo pipefail
m="$1"
out="${2:-dist}"
cd "$(dirname "$0")/.."
platform="$(scripts/module-platform.sh)"
(cd "crates/modules/$m" && cargo build --release)
mkdir -p "$out"
case "$platform" in
  windows-*)
    # Rust leaves no symbols in a release DLL (they go in the .pdb beside
    # it), so there is nothing to strip.
    cp "crates/modules/$m/target/release/$m.dll" "$out/${m}-${platform}.so"
    ;;
  macos-*)
    cp "crates/modules/$m/target/release/lib$m.dylib" "$out/${m}-${platform}.so"
    # -x: local symbols only; Mach-O's exported ones are the global ones.
    strip -x "$out/${m}-${platform}.so"
    ;;
  *)
    cp "crates/modules/$m/target/release/lib$m.so" "$out/${m}-${platform}.so"
    strip --strip-unneeded "$out/${m}-${platform}.so"
    ;;
esac
