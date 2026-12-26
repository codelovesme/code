#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
"""No workflow names an outside step by tag or branch.

Whoever can move a tag of an action can run what they like in the jobs that
use it, and some of ours publish releases. So each is named by its full
commit, with the version beside it for people and for Dependabot, which
changes both.

    python3 scripts/pinned_steps.py
"""

import pathlib
import re
import sys

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[1]
WHERE = (".github/**/*.yml", ".github/**/*.yaml",
         "templates/**/.github/**/*.yml", "templates/**/.github/**/*.yaml")  # fmt: skip
# The module template names our own action by its release: a release cannot
# name the commit it is itself. GitHub lets nobody move a `v*` tag of ours.
OURS = re.compile(r"codelovesme/code/setup@v\d+\.\d+\.\d+")


def outside_steps(node):
    """Every `uses:` in a workflow, however it is written down."""
    if isinstance(node, dict):
        for key, value in node.items():
            if key == "uses" and isinstance(value, str):
                yield value
            else:
                yield from outside_steps(value)
    elif isinstance(node, list):
        for value in node:
            yield from outside_steps(value)


def problems(text):
    for step in outside_steps(yaml.safe_load(text)):
        if step.startswith("./") or OURS.fullmatch(step):
            continue
        if step.startswith("docker://"):
            if not re.search(r"@sha256:[0-9a-f]{64}$", step):
                yield f"{step}: name the image by its sha256 digest"
        elif not re.search(r"@[0-9a-f]{40}$", step):
            yield f"{step}: name the step by its full commit, `@<commit> # <version>`"
        elif not re.search(re.escape(step) + r"[\"']? # \S", text):
            yield f"{step}: say which version this is, `# <version>` after it"


def main():
    found = [
        f"{path.relative_to(ROOT)}: {problem}"
        for pattern in WHERE
        for path in sorted(ROOT.glob(pattern))
        for problem in problems(path.read_text())
    ]
    print("\n".join(found) or "every outside step is named by its commit")
    return bool(found)


if __name__ == "__main__":
    sys.exit(main())
