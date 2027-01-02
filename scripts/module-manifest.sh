#!/usr/bin/env bash
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
# The manifest a module built here needs beside it before a program can link
# it: `scripts/module-manifest.sh arrays > arrays.json`. A released one has
# more to say, and publish-modules.yml writes that.
set -euo pipefail
cd "$(dirname "$0")/.."
jq --arg name "$1" \
  '{name: $name, version: "0.0.0", abi_version: 2, platforms: {}, capabilities: .}' \
  "crates/modules/$1/contract.json"
