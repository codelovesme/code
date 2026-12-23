#!/usr/bin/env bash
# Print the README's first steps, the `sh` blocks between its two
# `first-steps` marks, so that install-check.yml runs what a reader copies.
set -euo pipefail
readme="$(dirname "$0")/../README.md"
steps="$(sed -n '/^<!-- first-steps/,/^<!-- \/first-steps/p' "$readme" \
    | sed -n '/^```sh$/,/^```$/p' | sed '/^```/d')"
[[ "$steps" == *"install code"* && "$steps" == *"build --release"* ]] \
    || { echo "the README's first steps were not found" >&2; exit 1; }
printf '%s\n' "$steps"
