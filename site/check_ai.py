#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""What the site shows as Code's answers to an AI is what Code answers.

Usage: python3 site/check_ai.py /absolute/path/to/code

An answer on the page is shorter than the command's own, so every part of it
has to be somewhere in that. The program with the interpreter installs its two
modules, from the release of that `code`.
"""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SITE = Path(__file__).resolve().parent
sys.path.insert(0, str(SITE))
from ask import QUESTIONS  # noqa: E402


def part_of(shown, whole) -> bool:
    if isinstance(shown, dict):
        return isinstance(whole, dict) and all(name in whole and part_of(each, whole[name]) for name, each in shown.items())
    if isinstance(shown, list):
        return isinstance(whole, list) and len(shown) == len(whole) and all(map(part_of, shown, whole))
    return shown == whole


def anywhere(shown, whole) -> bool:
    inside = whole.values() if isinstance(whole, dict) else whole if isinstance(whole, list) else ()
    return part_of(shown, whole) or any(anywhere(shown, each) for each in inside)


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    cli = str(Path(sys.argv[1]).resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="code-site-ai-") as directory:
        root = Path(directory)

        def run(*arguments):
            return subprocess.run([cli, *arguments], cwd=root, text=True, capture_output=True)

        shutil.copyfile(SITE / "ai/cell.code", root / "cell.code")
        run("trace", "cell.code", "-o", "before.json").check_returncode()
        for name, _, arguments, program, answer, *_ in QUESTIONS:
            shutil.copyfile(SITE / f"ai/{program}.code", root / "cell.code")
            run("format", "--check", "cell.code").check_returncode()
            whole = run(*arguments.split())
            if not anywhere(json.loads(answer), json.loads(whole.stdout)):
                raise SystemExit(f"{name}: `code {arguments}` does not say\n{answer}\nbut\n{whole.stdout}")
            print(f"{name}: as shown")
        shutil.copyfile(SITE / "ai/gene.code", root / "gene.code")
        if run("install", "interpreter").returncode or run("install", "console").returncode:
            raise SystemExit("gene: its modules could not be installed")
        grown = run("run", "gene.code")
        if grown.stdout.strip() != "3":
            raise SystemExit(f"gene: {grown.stdout}{grown.stderr}")
        print("gene: as shown")


if __name__ == "__main__":
    main()
