#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
"""Every source file says whose it is and which license it is under.

    python3 scripts/notices.py           add the line where it is missing
    python3 scripts/notices.py --check   only say where it is missing

A file copied out of the tree then still says where it came from. It also keeps
the copies of LICENSE the same, and refuses a package that names another
license.

Without the line, on purpose: `.code` files, which are the language's examples
and tests, shown and copied as they are; `templates/`, which belongs to whoever
copies it; `benchmarks/`, whose results name their sources by hash; and what a
program writes (tree-sitter's parser).
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
LINE = (
    "Code, https://github.com/codelovesme/code. "
    "Copyright 2026 codelovesme. Code Language License."
)
COMMENT = {
    ".rs": ("// ", ""), ".c": ("/* ", " */"), ".h": ("/* ", " */"),
    ".js": ("// ", ""), ".mjs": ("// ", ""), ".ts": ("// ", ""),
    ".css": ("/* ", " */"), ".py": ("# ", ""), ".sh": ("# ", ""),
    ".scm": ("; ", ""),
}  # fmt: skip
WITHOUT = ("templates/", "benchmarks/", "editor/tree-sitter-code/src/")
LICENSES = [
    f"{folder}/LICENSE"
    for folder in (
        "crates/code-native",
        "crates/code-wasm/npm",
        "editor/tree-sitter-code",
        "editor/vscode",
        "editor/zed",
    )
]


def notice(name):
    before, after = COMMENT[pathlib.PurePath(name).suffix]
    return f"{before}{LINE}{after}\n"


def with_notice(name, text):
    """`text` with its line first, or second where the first is `#!`."""
    if text.startswith("#!") and not text.startswith("#!["):
        first, _, rest = text.partition("\n")
        return text if rest.startswith(notice(name)) else f"{first}\n{notice(name)}{rest}"
    return text if text.startswith(notice(name)) else notice(name) + text


def wants(name):
    return pathlib.PurePath(name).suffix in COMMENT and not name.startswith(WITHOUT)


def names_another(name, text):
    """A manifest's own license, when it is not this one."""
    if name.endswith("Cargo.toml"):
        return re.search(r"^license\s*=", text, re.M)
    if name.endswith("package.json"):
        return '"license": "SEE LICENSE IN LICENSE"' not in text
    return None


def tracked():
    listed = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    return [name for name in listed.splitlines() if (ROOT / name).is_file()]


def main():
    check = "--check" in sys.argv[1:]
    wrong = []
    for name in tracked():
        path = ROOT / name
        if wants(name):
            text = path.read_text()
            if (done := with_notice(name, text)) != text:
                wrong.append(f"{name}: no notice line")
                if not check:
                    path.write_text(done)
        elif name.endswith(("Cargo.toml", "package.json")) and not name.startswith("templates/"):
            if names_another(name, path.read_text()):
                sys.exit(f"{name}: names a license of its own; the Code Language License is in LICENSE")
    for name in LICENSES:
        if (ROOT / name).read_bytes() != (ROOT / "LICENSE").read_bytes():
            wrong.append(f"{name}: not the same as LICENSE")
            if not check:
                (ROOT / name).write_bytes((ROOT / "LICENSE").read_bytes())
    print("\n".join(wrong) or "every source file says whose it is")
    if check and wrong:
        sys.exit("`python3 scripts/notices.py` puts them right")


if __name__ == "__main__":
    main()
