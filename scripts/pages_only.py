#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""Says whether a change touches the website and the documents alone.

    scripts/pages_only.py FROM    # a commit; what follows it up to HEAD

Prints `pages_only=true` or `pages_only=false`, as a step of ci.yml writes it to
`$GITHUB_OUTPUT`. Such a change cannot move what the compiler does, so only the
tests that read a page run for it. Anything else, or not being able to tell, is
`false`: every test runs.
"""

import subprocess
import sys

PAGES = ("site/", "docs/", "skills/")
ALONE = ("README.md",)


def pages_only(paths: list[str]) -> bool:
    return bool(paths) and all(path.startswith(PAGES) or path in ALONE for path in paths)


def changed(since: str) -> list[str]:
    """Both names of a file that moved: one that left `src/` changed it."""
    done = subprocess.run(["git", "diff", "--name-only", "--no-renames", since, "HEAD"], capture_output=True, text=True)
    return done.stdout.splitlines() if done.returncode == 0 else []


if __name__ == "__main__":
    print(f"pages_only={str(len(sys.argv) == 2 and pages_only(changed(sys.argv[1]))).lower()}")
