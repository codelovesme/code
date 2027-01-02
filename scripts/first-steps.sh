#!/usr/bin/env bash
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
# Print the `sh` blocks between two marks of the reference, so that
# install-check.yml runs what a reader copies:
#
#   first-steps.sh           a first program (docs/reference/install.md)
#   first-steps.sh upgrade   moving to a new release (docs/reference/versions.md)
set -euo pipefail
case "${1:-first-steps}" in
    first-steps) mark=first-steps page=install.md first="cdlvsm install code" last="build --release" ;;
    upgrade) mark=upgrade-steps page=versions.md first="upgrade code" last="cdlvsm code upgrade" ;;
    *) echo "usage: first-steps.sh [upgrade]" >&2; exit 2 ;;
esac
page="$(dirname "$0")/../docs/reference/$page"
steps="$(sed -n "/^<!-- $mark/,/^<!-- \/$mark/p" "$page" \
    | sed -n '/^```sh$/,/^```$/p' | sed '/^```/d')"
[[ "$steps" == *"$first"* && "$steps" == *"$last"* ]] \
    || { echo "the steps were not found" >&2; exit 1; }
printf '%s\n' "$steps"
