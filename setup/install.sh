#!/usr/bin/env bash
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
# What action.yml runs: one release's package, unpacked into the runner's tool
# folder, and that folder on the path.
set -euo pipefail

releases="${CODE_RELEASES:-https://github.com/codelovesme/code/releases}"

fail() {
    echo "::error title=Code was not installed::$1"
    exit 1
}

case "$RUNNER_OS-$RUNNER_ARCH" in
    Linux-X64) platform=x86_64-linux ;;
    Linux-ARM64) platform=aarch64-linux ;;
    macOS-ARM64) platform=aarch64-macos ;;
    Windows-X64) platform=x86_64-windows ;;
    Windows-ARM64) platform=aarch64-windows ;;
    *) fail "there is no package for $RUNNER_OS on $RUNNER_ARCH" ;;
esac

package() { echo "$releases/download/$1/code-$1-$platform.tar.gz"; }
exists() { curl -sSfIL --retry 3 -o /dev/null "$1" 2>/dev/null; }

version="$VERSION"
if [[ -z "$version" ]]; then
    # The release this file is in.
    version="v$(sed -n 's/^version = "\(.*\)"$/\1/p' "$GITHUB_ACTION_PATH/../Cargo.toml" | head -1)"
elif [[ "$version" == latest ]]; then
    newest="$(curl -sSfIL --retry 3 -o /dev/null -w '%{url_effective}' "$releases/latest")"
    newest="${newest##*/}"
    # A small release can be for Linux only: then the newest one before it.
    for ((patch = ${newest##*.}; patch >= 0; patch--)); do
        version="${newest%.*}.$patch"
        exists "$(package "$version")" && break
    done
else
    version="v${version#v}"
fi
[[ "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] \
    || fail "'$version' is not a release: name one as v3.1.0, or latest"

# Windows writes a path its own way, and only there is there a cygpath.
if command -v cygpath > /dev/null; then
    here() { cygpath -u "$1"; }
    outside() { cygpath -w "$1"; }
else
    here() { echo "$1"; }
    outside() { echo "$1"; }
fi

tools="$(here "$RUNNER_TOOL_CACHE")"
home="$tools/code/$version/$platform"
if [[ ! -d "$home" ]]; then
    exists "$(package "$version")" || fail "$version has no package for $platform: see $releases"
    mkdir -p "$tools/code/$version"
    unpacked="$(mktemp -d "$tools/code/$version/unpacking.XXXXXX")"
    curl -sSfL --retry 3 "$(package "$version")" | tar -xzf - -C "$unpacked" --strip-components=1
    mv "$unpacked" "$home"
fi
"$home/code" --version

outside "$home" >> "$GITHUB_PATH"
echo "version=$version" >> "$GITHUB_OUTPUT"
