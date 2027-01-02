#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""Broken input must be refused, never crash the tools.

    scripts/fuzz/crash.py CODE_BIN START COUNT [--out DIR]

Each random program (gen.py) is damaged a few characters at a time (tokens
inserted, text deleted, characters swapped), then given to `code run
--interpret`, `code build` and `code format`. Exit 0 or 1 is fine (an
error is the right answer to most of these); anything else, a panic
included, is kept in DIR/crash with its stderr."""
import os, random, subprocess, sys
from pathlib import Path

D = Path(__file__).parent
TOKENS = ["(", ")", "[", "]", "{", "}", ",", "=", "+=", "$", "\"", "\\", "|", "\n", "    ",
          "loop", "if", "over", "send", "emit", "to", "get", "return", "∈", "≤", ".", "-", "*", "/",
          "0", "1e", "length", "break", "\t", "é", "\x00", "#", ";", "==", "x", "Foo", "=>", "link"]


def damage(src, r):
    s = list(src)
    for _ in range(r.randint(1, 6)):
        if not s:
            break
        i = r.randrange(len(s))
        k = r.random()
        if k < 0.4:
            s.insert(i, r.choice(TOKENS))
        elif k < 0.7:
            del s[i:i + r.randint(1, 5)]
        else:
            j = r.randrange(len(s))
            s[i], s[j] = s[j], s[i]
    return "".join(s)


def broken_program(seed):
    """The damaged program for `seed`: gen.py's program with a few edits, or
    now and then nesting far past anything written by hand."""
    r = random.Random(seed)
    src = subprocess.run([sys.executable, D / "gen.py", str(seed % 997)], capture_output=True, text=True).stdout
    broken = damage(src, r)
    if seed % 10 == 0:
        d = r.choice([200, 5000, 50000])
        broken = r.choice([f"x = {'(' * d}1{')' * d}\n", f"x = {'[' * d}{']' * d}\n",
                           f"x = 1{' + 1' * d}\n", f"x = {'-' * d}1\n",
                           f"x = [1]\ny = x{'[0]' * d}\n"])
    return broken


def main():
    code, start, count = str(Path(sys.argv[1]).resolve()), int(sys.argv[2]), int(sys.argv[3])
    out = Path(sys.argv[sys.argv.index("--out") + 1]) if "--out" in sys.argv else Path("fuzz-out")
    work = out / "crash-work"; work.mkdir(parents=True, exist_ok=True)
    kept = out / "crash"; kept.mkdir(exist_ok=True)
    env = dict(os.environ, CODE_CACHE="0", CODE_TEST="1")
    crashes = 0
    for seed in range(start, start + count):
        broken = broken_program(seed)
        for name, cmd in [("run", [code, "run", "--interpret", "m.code"]),
                          ("build", [code, "build", "m.code", "-o", "m"]),
                          ("format", [code, "format", "m.code"])]:
            (work / "m.code").write_text(broken, encoding="utf-8")
            try:
                p = subprocess.run(cmd, capture_output=True, text=True, timeout=60, env=env, cwd=work)
                rc, err = p.returncode, p.stderr
            except subprocess.TimeoutExpired:
                rc, err = "timeout", ""
            if rc not in (0, 1):
                crashes += 1
                (kept / f"{name}_{seed}.code").write_text(broken, encoding="utf-8")
                (kept / f"{name}_{seed}.txt").write_text(f"rc={rc}\n{err}")
                print(f"CRASH {name} seed {seed} rc {rc}", flush=True)
    print(f"done {count}, crashes {crashes}")


if __name__ == "__main__":
    main()
