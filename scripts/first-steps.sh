#!/usr/bin/env bash
# Print the reference's first steps, the `sh` blocks between the two
# `first-steps` marks of docs/reference/install.md, so that install-check.yml runs what a reader copies.
set -euo pipefail
page="$(dirname "$0")/../docs/reference/install.md"
steps="$(sed -n '/^<!-- first-steps/,/^<!-- \/first-steps/p' "$page" \
    | sed -n '/^```sh$/,/^```$/p' | sed '/^```/d')"
[[ "$steps" == *"install code"* && "$steps" == *"build --release"* ]] \
    || { echo "the first steps were not found" >&2; exit 1; }
printf '%s\n' "$steps"
