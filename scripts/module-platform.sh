#!/usr/bin/env bash
# Prints this machine's module platform, as `code install` keys a module's
# assets (src/module_install.rs `current_platform`): linux-x86_64,
# linux-arm64, macos-arm64, macos-x86_64. Sourced by the build-module
# scripts; fingerprinted with them (scripts/module-hashes.sh).
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) echo linux-x86_64 ;;
  Linux-aarch64 | Linux-arm64) echo linux-arm64 ;;
  Darwin-arm64) echo macos-arm64 ;;
  Darwin-x86_64) echo macos-x86_64 ;;
  *) echo "no module platform for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
