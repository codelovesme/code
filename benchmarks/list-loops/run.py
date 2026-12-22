#!/usr/bin/env python3
"""List loops, Code vs C: the compiled-algorithms and compiled-workloads
programs, built from this checkout's compiler, timed as fresh processes.

    CODE_BIN=target/release/code benchmarks/list-loops/run.py <scratch dir> [--runs 9]

Unlike those benchmarks' own runners this takes any compiler (not only the
published release) and prints a table; it records nothing. Medians, pinned
to one CPU. Run it on an idle machine: these are milliseconds.
"""
import argparse, importlib.util, os, statistics, subprocess, time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def load(path):
    spec = importlib.util.spec_from_file_location(path.parent.name.replace('-', '_'), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('out', type=Path)
    parser.add_argument('--runs', type=int, default=9)
    args = parser.parse_args()
    code = os.environ.get('CODE_BIN', 'code')
    args.out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, CODE_CACHE='0')
    algorithms = load(REPO/'benchmarks/compiled-algorithms/run.py')
    workloads = load(REPO/'benchmarks/compiled-workloads/run.py')
    jobs = []
    for name, size in algorithms.CASES:
        count, total = algorithms.prime_oracle(size) if name == 'sieve' else (0, 0)
        jobs.append((algorithms.HERE, name, size, {'__SIZE__': size, '__COUNT__': count, '__SUM__': total}))
    for name, size in workloads.CASES:
        jobs.append((workloads.HERE, name, size, {'__SIZE__': size, '__EXPECTED__': workloads.oracle(name, size)}))
    os.sched_setaffinity(0, {min(os.sched_getaffinity(0))})
    for here, name, size, subs in jobs:
        binaries = {}
        for suffix in ['code', 'c']:
            source = (here/f'{name}.{suffix}').read_text()
            for key, value in subs.items():
                source = source.replace(key, str(value))
            path = args.out/f'{name}_{size}.{suffix}'
            path.write_text(source)
            binary = args.out/f'{name}_{size}-{suffix}'
            command = ([code, 'build', path, '--release', '-o', binary] if suffix == 'code' else
                       ['gcc', '-std=c17', '-O2', '-march=native', '-ffp-contract=off', path, '-o', binary])
            subprocess.run(list(map(str, command)), check=True, env=env, capture_output=True)
            binaries[suffix] = binary
        samples = {key: [] for key in binaries}
        for _ in range(args.runs):
            for key, binary in binaries.items():
                start = time.perf_counter()
                subprocess.run([binary], check=True)
                samples[key].append(time.perf_counter() - start)
        c, ours = (statistics.median(samples[k]) * 1000 for k in ['c', 'code'])
        print(f'{name}_{size:<9} C {c:7.1f} ms   Code {ours:7.1f} ms   {ours / c:5.2f}x', flush=True)


if __name__ == '__main__':
    main()
