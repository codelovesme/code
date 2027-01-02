#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""What may change without the version saying so: nothing that breaks.

    scripts/promise.py            # compare this tree with the last release
    scripts/promise.py --fetch    # the same, fetching that release's tag first
    scripts/promise.py --release  # and the notes of this version must be there

`docs/reference/versions.md` promises that a program which runs on one release
goes on running, and means the same, until the first number of the language
version moves; and that no module, handler or command goes away until the first
number of the release does. This holds the tree to it, against the newest
`vX.Y.Z` tag that is not this commit:

  - a fixture (`tests/**/*.code`) of that release is still there, unedited. One
    that shows something refused (`fail_*`) may go when the language gains it.
    `tests/corrected-fixtures.txt` names the rare correction;
  - every module, handler and command of that release is still there;
  - `docs/releases/<version>.md` says what happened to the language.

The promise starts with the first release that has a language version (3.0.0).
Against an older one there is nothing to hold to. `bump-version.py` asks the
same questions to say which part of the number has to move.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LANGUAGE = "src/lib.rs"
COMMANDS = "src/main.rs"
CORRECTED = "tests/corrected-fixtures.txt"
SECTIONS = ["## Language", "## Tools", "## Modules"]
PARTS = ["patch", "minor", "major"]


def git(root: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=root, capture_output=True, text=True, check=True).stdout


def numbers(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.removeprefix("v").split("."))


class Tree:
    """The files of a tag, or with no tag, the ones on disk."""

    def __init__(self, root: Path, tag: str | None = None):
        self.root, self.tag = root, tag
        listed = git(root, "ls-tree", "-r", "--name-only", tag) if tag else git(
            root, "ls-files", "--cached", "--others", "--exclude-standard"
        )
        self.paths = [p for p in listed.splitlines() if tag or (root / p).is_file()]

    def read(self, path: str) -> str:
        if path not in self.paths:
            return ""
        return git(self.root, "show", f"{self.tag}:{path}") if self.tag else (self.root / path).read_text()

    def version(self) -> str:
        found = re.search(r'^version = "([^"]+)"', self.read("Cargo.toml"), re.M)
        return found.group(1) if found else sys.exit("no version in Cargo.toml")

    def language(self) -> str | None:
        found = re.search(r'^pub const LANGUAGE_VERSION: &str = "(\d+\.\d+)";', self.read(LANGUAGE), re.M)
        return found.group(1) if found else None

    def commands(self) -> set[str]:
        """The names in `code --help`'s list of commands."""
        listed = re.search(r"^commands:\n(.*?)\n\n", self.read(COMMANDS), re.M | re.S)
        return set(re.findall(r"^  ([a-z][a-z-]*)", listed.group(1), re.M)) if listed else set()

    def handlers(self) -> dict[str, set[str]]:
        """Each module's handlers, from its contract."""
        found = {}
        for path in self.paths:
            module = re.fullmatch(r"crates/modules/([^/]+)/contract\.json", path)
            if module:
                contract = json.loads(self.read(path))
                found[module.group(1)] = {h["name"] for h in contract["handler_contracts"]}
        return found


def last_release(root: Path, fetch: bool = False) -> str | None:
    """The newest `vX.Y.Z` that is not the commit being looked at."""
    if fetch:
        listed = git(root, "ls-remote", "--tags", "origin")
        tags = {m.group(1): line.split()[0] for line in listed.splitlines()
                if (m := re.search(r"refs/tags/(v\d+\.\d+\.\d+)(?:\^\{\})?$", line))}
    else:
        tags = {t: git(root, "rev-parse", f"{t}^{{commit}}").strip()
                for t in git(root, "tag").split() if re.fullmatch(r"v\d+\.\d+\.\d+", t)}
    head = git(root, "rev-parse", "HEAD").strip()
    earlier = [tag for tag, commit in tags.items() if commit != head]
    if not earlier:
        return None
    tag = max(earlier, key=numbers)
    if fetch:
        git(root, "fetch", "--quiet", "--depth", "1", "origin", f"refs/tags/{tag}:refs/tags/{tag}")
    return tag


def corrected(now: Tree, since: str) -> set[str]:
    """The fixtures `CORRECTED` allows an edit of, after the release `since`."""
    allowed = set()
    for line in now.read(CORRECTED).splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        entry = re.fullmatch(r"(\d+\.\d+\.\d+) (tests/\S+\.code): (.+)", line)
        if not entry:
            sys.exit(f"{CORRECTED}: want `X.Y.Z tests/name.code: why`, got: {line}")
        if numbers(entry.group(1)) > numbers(since):
            allowed.add(entry.group(2))
    return allowed


def changes(root: Path, tag: str) -> list[tuple[str, str]]:
    """What the version has to say about the difference from `tag`: the part
    that has to move, and why. Empty before the promise began."""
    was, now = Tree(root, tag), Tree(root)
    if was.language() is None:
        return []
    found = []
    old, new = numbers(was.language()), numbers(now.language() or "0.0")
    if new[0] != old[0]:
        found.append(("major", f"the language went from {was.language()} to {now.language()}"))
    elif new > old:
        found.append(("minor", f"the language went from {was.language()} to {now.language()}"))
    elif new < old:
        found.append(("major", f"the language went back from {was.language()} to {now.language()}"))
    for name in sorted(was.commands() - now.commands()):
        found.append(("major", f"the command `{name}` is gone"))
    for name in sorted(now.commands() - was.commands()):
        found.append(("minor", f"a new command, `{name}`"))
    before, after = was.handlers(), now.handlers()
    for module in sorted(before.keys() | after.keys()):
        if module not in after:
            found.append(("major", f"the module `{module}` is gone"))
        elif module not in before:
            found.append(("minor", f"a new module, `{module}`"))
        else:
            for name in sorted(before[module] - after[module]):
                found.append(("major", f"`{module}` no longer answers `{name}`"))
            for name in sorted(after[module] - before[module]):
                found.append(("minor", f"`{module}` answers `{name}`"))
    return found


def moved(old: str, new: str) -> str | None:
    """Which part of the number moved from `old` to `new`."""
    for part, a, b in zip(reversed(PARTS), numbers(old), numbers(new)):
        if a != b:
            return part
    return None


def too_small(old: str, new: str, found: list[tuple[str, str]]) -> list[str]:
    """The changes that `old` -> `new` does not own up to. A tree still on the
    released number has only to break nothing: what it added is asked for when
    the number moves."""
    part = moved(old, new)
    least = PARTS.index(part or "minor")
    return [f"{why}: the release's {'first' if need == 'major' else 'second'} number has to move"
            for need, why in found if PARTS.index(need) > least]


def edited_fixtures(root: Path, tag: str) -> list[str]:
    was, now = Tree(root, tag), Tree(root)
    if was.language() is None:
        return []
    old, new = numbers(was.language()), numbers(now.language() or "0.0")
    if new[0] != old[0]:
        return []
    allowed = corrected(now, was.version())
    wrong = []
    for line in git(root, "diff", "--name-status", "--no-renames", tag, "--", "tests").splitlines():
        status, path = line.split("\t")
        if status == "A" or not path.endswith(".code") or path in allowed:
            continue
        if Path(path).name.startswith("fail_") and new > old:
            continue
        what = "is gone" if status == "D" else "was edited"
        wrong.append(
            f"{path} {what} since {tag}: a program of language {was.language()} keeps its meaning. "
            f"Add a fixture instead; a correction is named, with its reason, in {CORRECTED}"
        )
    return wrong


def notes(root: Path, tag: str | None, required: bool) -> list[str]:
    """What is wrong with this version's release notes."""
    now = Tree(root)
    path = f"docs/releases/{now.version()}.md"
    if now.language() is None:
        return []
    if path not in now.paths:
        return [f"{path} is missing: `scripts/bump-version.py` writes its outline"] if required else []
    text = now.read(path)
    first = re.fullmatch(r"Language: (\d+\.\d+), (.+)", text.split("\n", 1)[0])
    if not first or first.group(1) != now.language():
        return [f"{path}: the first line is `Language: {now.language()}, unchanged`, or what was added"]
    wrong = []
    was = Tree(root, tag) if tag is not None else None
    same = was is not None and was.language() == now.language()
    # Work that follows a release still has its number, and its notes: they
    # were held to the release before that one when it went out.
    out = was is not None and was.version() == now.version()
    if not out and same != (first.group(2).rstrip(".") == "unchanged"):
        wrong.append(f"{path}: the language {'did not change' if same else 'changed'} since {tag}, and the first line says otherwise")
    headings = [line for line in text.splitlines() if line.startswith("## ")]
    if headings[:3] != SECTIONS:
        wrong.append(f"{path}: wants the parts {', '.join(SECTIONS)}, in this order")
    if "TODO" in text:
        wrong.append(f"{path}: a TODO is left")
    return wrong


def outline(root: Path, tag: str | None, found: list[tuple[str, str]]) -> str:
    """The release notes to fill in, with what can be read from the tree."""
    now = Tree(root)
    same = tag is not None and Tree(root, tag).language() == now.language()
    line = "unchanged" if same else "TODO what was added"
    tools = [why for _, why in found if "command" in why]
    modules = [why for _, why in found if "language" not in why and "command" not in why]

    def part(items: list[str]) -> str:
        return "\n".join(f"- {item[0].upper()}{item[1:]}." for item in items) + ("\n" if items else "")

    return (
        f"Language: {now.language()}, {line}\n\n"
        f"## Language\n\n{'Nothing changed.' if same else 'TODO'}\n\n"
        f"## Tools\n\n{part(tools)}TODO\n\n"
        f"## Modules\n\n{part(modules)}TODO\n"
    )


def check(root: Path, fetch: bool = False, release: bool = False) -> list[str]:
    tag = last_release(root, fetch)
    if tag is None:
        return ["no release to compare with (try --fetch)"]
    was, now = Tree(root, tag), Tree(root)
    if now.language() is None:
        return [f"no LANGUAGE_VERSION in {LANGUAGE}"]
    corrected(now, was.version())  # reads the list even when nothing needs it
    return (
        too_small(was.version(), now.version(), changes(root, tag))
        + edited_fixtures(root, tag)
        + notes(root, tag, release)
    )


def main() -> None:
    flags = set(sys.argv[1:])
    if flags - {"--fetch", "--release"}:
        sys.exit(__doc__.split("\n\n")[1])
    wrong = check(ROOT, "--fetch" in flags, "--release" in flags)
    for line in wrong:
        print(f"error: {line}")
    if wrong:
        sys.exit(1)
    print("nothing that breaks a program is unsaid")


if __name__ == "__main__":
    main()
