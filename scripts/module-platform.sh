#!/usr/bin/env bash
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
# Prints this machine's module platform, as `code install` keys a module's
# assets (src/module_install.rs `current_platform`): linux-x86_64,
# linux-arm64, macos-arm64, macos-x86_64, windows-x86_64, windows-arm64.
# On Windows it is what Rust builds for: Git's bash is an emulated program on
# an ARM machine, and to it `uname` and `PROCESSOR_ARCHITECTURE` both say
# x86_64 (v2.41.1's ARM modules were named so, and none was published). Sourced
# by the build-module scripts; fingerprinted with them (scripts/module-hashes.sh).
case "$(uname -s)" in
  MINGW* | MSYS*)
    host="$(rustc -vV | sed -n 's/^host: //p')"
    case "$host" in
      x86_64-*) echo windows-x86_64 ;;
      aarch64-*) echo windows-arm64 ;;
      *) echo "no module platform for Windows on ${host:-?}" >&2; exit 1 ;;
    esac
    exit 0 ;;
esac
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) echo linux-x86_64 ;;
  Linux-aarch64 | Linux-arm64) echo linux-arm64 ;;
  Darwin-arm64) echo macos-arm64 ;;
  Darwin-x86_64) echo macos-x86_64 ;;
  *) echo "no module platform for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
