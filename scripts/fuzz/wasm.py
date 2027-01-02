#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""The browser backend against the interpreter.

    scripts/fuzz/wasm.py CODE_BIN START COUNT [--release] [--out DIR]

Each random program (gen.py) that runs cleanly interpreted has its printed
lines turned into `assert`s, is built for wasm, and run under node: every
assert must hold. Needs node and the `console` module."""
import json, os, subprocess, sys
from pathlib import Path

D = Path(__file__).parent
code, start, count = str(Path(sys.argv[1]).resolve()), int(sys.argv[2]), int(sys.argv[3])
release = "--release" in sys.argv
out_dir = Path(sys.argv[sys.argv.index("--out") + 1]) if "--out" in sys.argv else Path("fuzz-out")
# Absolute: the programs run in a folder of their own, where a relative path
# would name nothing, and both ways would "agree" on that error.
out_dir = out_dir.resolve()
work = out_dir / "wasm-work"; work.mkdir(parents=True, exist_ok=True)
bad = out_dir / "wasm-bad"; bad.mkdir(exist_ok=True)
env = dict(os.environ, CODE_CACHE="0", CODE_TEST="1")
HOST = r"""
import { readFileSync } from 'node:fs';
const dec = new TextDecoder(), enc = new TextEncoder();
let memory;
const env = {
  code_host_error(ptr, len) { throw new Error('wasm error: ' + dec.decode(new Uint8Array(memory.buffer, ptr, len))); },
  code_host_now() { return Date.now() / 1000; },
  code_host_tz_offset() { return -new Date().getTimezoneOffset(); },
  code_host_number_exact(value, ptr, cap) { const b = enc.encode(value.toExponential(40)); if (b.length >= cap) return -1; new Uint8Array(memory.buffer).set(b, ptr); return b.length; },
  code_host_number_parse(ptr, len) { return Number(dec.decode(new Uint8Array(memory.buffer, ptr, len))); },
  code_host_number_shortest(value, ptr, cap) { const b = enc.encode(value.toExponential().replace(/^-|e.*$|\./g, '')); if (b.length >= cap) return 0; new Uint8Array(memory.buffer).set(b, ptr); return b.length; },
};
const { instance } = await WebAssembly.instantiate(readFileSync(process.argv[2]), { env });
memory = instance.exports.memory;
// An assert that does not hold throws, instead of being lost.
instance.exports.code_tell_failures();
const rc = instance.exports.main();
if (rc !== 0) { console.log('main returned ' + rc); process.exit(1); }
"""
# Not beside the program: `code build -t wasm` writes its own host.mjs there.
runner = out_dir / "wasm-runner.mjs"; runner.write_text(HOST)
diffs = tested = 0
for seed in range(start, start + count):
    src = subprocess.run([sys.executable, D / "gen.py", str(seed)], capture_output=True, text=True).stdout
    p = work / f"p{seed}.code"; p.write_text(src)
    i = subprocess.run([code, "run", "--no-check", str(p)], capture_output=True, text=True, env=dict(env, CODE_RUN="interpret"), cwd=work)
    if i.returncode != 0:
        p.unlink()
        continue  # only programs that run cleanly: their printed lines become asserts
    lines = i.stdout.splitlines()
    out, n = [], 0
    for line in src.splitlines():
        if line.startswith('link "console.so"'):
            continue
        if line.startswith("send Print { value = "):
            var = line[len("send Print { value = "):].split(" ")[0]
            expected = json.dumps(lines[n], ensure_ascii=False).replace("$", "\\$"); n += 1
            out.append(f"assert {var} = {expected}")
        else:
            out.append(line)
    q = work / f"w{seed}.code"; q.write_text("\n".join(out) + "\n")
    wasm = work / f"w{seed}.wasm"
    b = subprocess.run([code, "build", "--no-check", str(q), "-t", "wasm", "-o", str(wasm)] + (["-r"] if release else []), capture_output=True, text=True, env=env, cwd=work)
    if b.returncode != 0:
        res = "build: " + b.stderr
    else:
        r = subprocess.run(["node", str(runner.resolve()), str(wasm.resolve())], capture_output=True, text=True, timeout=60)
        res = None if r.returncode == 0 else (r.stdout + r.stderr)
    tested += 1
    if res:
        diffs += 1
        (bad / f"w{seed}.code").write_text(q.read_text())
        (bad / f"w{seed}.txt").write_text(res)
        print(f"DIFF seed {seed}: {res.strip().splitlines()[0][:200]}", flush=True)
    for f in (p, q, wasm):
        f.unlink(missing_ok=True)
    for extra in work.glob(f"w{seed}*"):
        extra.unlink()
print(f"done {count}, tested {tested}, diffs {diffs}")
