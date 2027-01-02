#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""The modules other people publish: community/modules.json.

    scripts/community.py add <manifest-url> ["What it does."]
    scripts/community.py check                  # the list itself, no network
    scripts/community.py check --against <rev>  # and the releases of the
                                                # entries <rev> does not have

`code install <name>` finds a module there, and the site's catalog shows it.
community/README.md says how one gets in and what is checked.
"""

import hashlib
import json
import re
import subprocess
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
INDEX = "community/modules.json"
FIELDS = ["version", "description", "handlers", "platforms", "manifest", "sha256"]
NAME = re.compile(r"[a-z][a-z0-9_]{1,39}")
MANIFEST = re.compile(r"https://github\.com/[\w.-]+/[\w.-]+/releases/download/[\w.+-]+/([a-z0-9_]+)\.json")
FILE = re.compile(r"[A-Za-z0-9_+-][A-Za-z0-9._+-]*")
AT_MOST = 200_000_000


def first_party(root: Path) -> set[str]:
    listed = re.search(r"FIRST_PARTY: &\[&str\] = &\[(.*?)\];", (root / "src/module_install.rs").read_text(), re.S)
    return set(re.findall(r'"([^"]+)"', listed.group(1)))


def one_letter_away(a: str, b: str) -> bool:
    """A letter more, less, changed, or two swapped: how a name is mistyped."""
    if a == b or abs(len(a) - len(b)) > 1:
        return False
    if len(a) == len(b):
        differ = [i for i in range(len(a)) if a[i] != b[i]]
        return len(differ) == 1 or (
            len(differ) == 2 and differ[1] == differ[0] + 1 and a[differ[0]] == b[differ[1]] and a[differ[1]] == b[differ[0]]
        )
    short, long = sorted((a, b), key=len)
    return any(long[:i] + long[i + 1:] == short for i in range(len(long)))


def wrong_with(name: str, entry: dict, ours: set[str]) -> list[str]:
    """What is wrong with an entry as it is written."""
    said = []
    if not NAME.fullmatch(name):
        said.append("a name is 2 to 40 of a-z, 0-9 and _, and starts with a letter")
    if name in ours:
        said.append("a first-party module has this name")
    # Short names are all close to one another: `fs` and `tls` are no slip.
    near = sorted(other for other in ours if len(other) > 3 and one_letter_away(name, other))
    if near:
        said.append(f"one letter away from the first-party module {near[0]}")
    if sorted(entry) != sorted(FIELDS):
        return said + [f"an entry has exactly: {', '.join(FIELDS)}"]
    address = MANIFEST.fullmatch(entry["manifest"])
    if not address or address.group(1) != name:
        said.append(f"the manifest is not https://github.com/OWNER/REPOSITORY/releases/download/TAG/{name}.json")
    if not re.fullmatch(r"[0-9a-f]{64}", entry["sha256"]):
        said.append("sha256 is not a sha256")
    if not 10 <= len(entry["description"]) <= 160 or "\n" in entry["description"]:
        said.append("the description is one line of 10 to 160 characters")
    return said


def fetch(url: str) -> bytes:
    with urllib.request.urlopen(url, timeout=120) as answer:
        data = answer.read(AT_MOST + 1)
    if len(data) > AT_MOST:
        raise OSError(f"{url} is over {AT_MOST // 1_000_000} MB")
    return data


def released(url: str, description: str, fetch=fetch) -> tuple[str, dict]:
    """The entry for the release at `url`, whose files are what it says."""
    text = fetch(url)
    manifest = json.loads(text)
    if not manifest.get("platforms"):
        raise ValueError("the manifest names no file for any platform")
    if not (manifest.get("capabilities") or {}).get("handler_contracts"):
        raise ValueError("the manifest does not say what the module takes and answers (capabilities.handler_contracts)")
    for platform, file in sorted(manifest["platforms"].items()):
        if not FILE.fullmatch(file["asset"]):
            raise ValueError(f"{platform}: '{file['asset']}' is not a plain file name")
        found = hashlib.sha256(fetch(f"{url.rsplit('/', 1)[0]}/{file['asset']}")).hexdigest()
        if found != file["sha256"].lower():
            raise ValueError(f"{platform}: {file['asset']} has the hash {found}, not the one the manifest names")
    return manifest["name"], {
        "version": manifest["version"],
        "description": description,
        "handlers": manifest.get("handlers", []),
        "platforms": sorted(p for p in manifest["platforms"] if not p.endswith("-static")),
        "manifest": url,
        "sha256": hashlib.sha256(text).hexdigest(),
    }


def written(modules: dict) -> str:
    return json.dumps({"modules": dict(sorted(modules.items()))}, indent=1, ensure_ascii=False) + "\n"


def check(root: Path, before: dict | None = None, fetch=fetch) -> list[str]:
    """What is wrong with the list; with `before`, its new entries' releases too."""
    text = (root / INDEX).read_text()
    modules = json.loads(text)["modules"]
    ours, said = first_party(root), []
    if text != written(modules):
        said.append(f"{INDEX}: not as scripts/community.py writes it")
    for name, entry in modules.items():
        found = wrong_with(name, entry, ours)
        if not found and before is not None and before.get(name) != entry:
            try:
                if released(entry["manifest"], entry["description"], fetch) != (name, entry):
                    found = ["the entry does not say what its manifest says"]
            except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
                found = [f"its release does not hold: {e}"]
        said += [f"{name}: {what}" for what in found]
    return said


def main(args: list[str]) -> None:
    if args[:1] == ["add"] and len(args) in (2, 3):
        modules = json.loads((ROOT / INDEX).read_text())["modules"]
        try:
            name, entry = released(args[1], "")
        except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
            sys.exit(f"community: {args[1]}: {e}")
        entry["description"] = args[2] if len(args) == 3 else modules.get(name, {}).get("description", "")
        wrong = wrong_with(name, entry, first_party(ROOT))
        if wrong:
            sys.exit("\n".join(f"community: {name}: {what}" for what in wrong))
        (ROOT / INDEX).write_text(written({**modules, name: entry}))
        print(f"{name} {entry['version']} is in {INDEX}")
    elif args == ["check"] or (args[:2] == ["check", "--against"] and len(args) == 3):
        before = None
        if len(args) == 3:
            shown = subprocess.run(["git", "show", f"{args[2]}:{INDEX}"], cwd=ROOT, capture_output=True, text=True)
            before = json.loads(shown.stdout)["modules"] if shown.returncode == 0 else {}
        said = check(ROOT, before)
        if said:
            sys.exit("\n".join(f"community: {what}" for what in said))
        print("community: the list holds")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
