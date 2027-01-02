#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""Differential fuzzing: random programs (gen.py) run interpreted and compiled.

    scripts/fuzz/run.py CODE_BIN START COUNT [--release] [--out DIR]

Every program must answer the same both ways: the same output, both
succeeding or both failing with the same error, place included; compiled ones
also leak nothing (CODE_CHECK_LEAKS). Programs that differ are kept in
DIR/bad with both outputs. Needs the `console` module installed (`code
install console`)."""
import os, subprocess, sys
from pathlib import Path

D = Path(__file__).parent
code, start, count = str(Path(sys.argv[1]).resolve()), int(sys.argv[2]), int(sys.argv[3])
release = "--release" in sys.argv
out = Path(sys.argv[sys.argv.index("--out") + 1]) if "--out" in sys.argv else Path("fuzz-out")
# Absolute: the programs run in a folder of their own, where a relative path
# would name nothing, and both ways would "agree" on that error.
out = out.resolve()
work = out / "work"; work.mkdir(parents=True, exist_ok=True)
bad = out / "bad"; bad.mkdir(exist_ok=True)
env = dict(os.environ, CODE_CACHE="0", CODE_TEST="1")
diffs = 0
for seed in range(start, start + count):
    # Every other one as a program runs by itself, where a failure nobody takes
    # is lost: that has to be the same both ways too.
    env["CODE_TEST"] = "1" if seed % 2 == 0 else ""
    src = work / f"p{seed}.code"
    src.write_text(subprocess.run([sys.executable, D / "gen.py", str(seed)], capture_output=True, text=True).stdout)
    def go(cmd, extra=None):
        try:
            p = subprocess.run(cmd, capture_output=True, text=True, timeout=30, env=dict(env, **(extra or {})), cwd=work)
            return p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired:
            return "timeout", "", ""
    i = go([code, "run", "--no-check", str(src)], {"CODE_RUN": "interpret"})
    exe = work / f"p{seed}"
    b = go([code, "build", "--no-check", str(src), "-o", str(exe)] + (["-r"] if release else []))
    if b[0] != 0:
        c = ("build", b[1], b[2])
    else:
        c = go([str(exe)], {"CODE_CHECK_LEAKS": "1"})
        exe.unlink(missing_ok=True)
    # The status too: a program may give itself one.
    same = i[0] == (1 if c[0] == "build" else c[0]) and i[1] == c[1]
    # Both failing: the message and the place it points at should match too.
    if same and i[0] != 0 and i[2].strip() != c[2].strip():
        same = False
    if not same:
        diffs += 1
        (bad / f"p{seed}.code").write_text(src.read_text())
        (bad / f"p{seed}.txt").write_text(f"interp rc={i[0]}\n{i[1]}\n{i[2]}\n---- compiled rc={c[0]}\n{c[1]}\n{c[2]}\n")
        print(f"DIFF seed {seed}", flush=True)
    src.unlink()
print(f"done {count}, diffs {diffs}")
