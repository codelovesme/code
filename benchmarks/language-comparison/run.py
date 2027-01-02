#!/usr/bin/env python3
"""Run the small Code/C/Java/Python/JavaScript/Rust/Go comparison benchmark."""

from __future__ import annotations

import argparse
import csv
import datetime as dt
import json
import os
import platform
import random
import shlex
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
ITERATIONS = 100_000
REPETITIONS = 100
TOTAL_ITERATIONS = ITERATIONS * REPETITIONS


def command_from_env(name: str, default: str) -> list[str]:
    return shlex.split(os.environ.get(name, default))


def checked(
    command: list[str], cwd: Path, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(command, cwd=cwd, env=env, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(command)}\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result


def version(command: list[str], cwd: Path) -> str:
    result = subprocess.run(command, cwd=cwd, text=True, capture_output=True)
    return (result.stdout + result.stderr).strip().splitlines()[0]


def cpu_model() -> str:
    try:
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return "unknown"


def os_description() -> str:
    try:
        for line in Path("/etc/os-release").read_text().splitlines():
            if line.startswith("PRETTY_NAME="):
                return line.split("=", 1)[1].strip().strip('"')
    except OSError:
        pass
    return platform.platform()


def optional_version(command: list[str], cwd: Path) -> str | None:
    try:
        return version(command, cwd)
    except OSError:
        return None


def median(values: list[float]) -> float:
    return statistics.median(values)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=7, help="timed process launches per mode")
    parser.add_argument("--compile-runs", type=int, default=5, help="timed compiler launches")
    parser.add_argument("--no-pin", action="store_true", help="do not pin child processes to one CPU")
    parser.add_argument("--output-dir", type=Path, required=True, help="where to write CSV and JSON results")
    args = parser.parse_args()
    if args.runs < 1 or args.compile_runs < 1:
        parser.error("--runs and --compile-runs must be positive")
    if platform.system() != "Linux":
        parser.error("peak RSS measurements require Linux (wait4 reports KiB)")

    code = command_from_env("CODE_BIN", "code")
    cc = command_from_env("CC", "gcc")
    javac = command_from_env("JAVAC", "javac")
    java = command_from_env("JAVA", "java")
    python = command_from_env("PYTHON", "python3")
    node = command_from_env("NODE", "node")
    rustc = command_from_env("RUSTC", "rustc")
    go = command_from_env("GO", "go")

    pinned_cpu = None
    if not args.no_pin and hasattr(os, "sched_getaffinity"):
        allowed = sorted(os.sched_getaffinity(0))
        if allowed:
            pinned_cpu = allowed[0]
            os.sched_setaffinity(0, {pinned_cpu})

    args.output_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="code-language-benchmark-") as temp_name:
        temp = Path(temp_name)
        peak = temp / "peak"
        checked(cc + ["-std=c17", "-O2", "-Wall", "-Wextra", "-Werror",
                      str(HERE / "peak.c"), "-o", str(peak)], REPO)
        code_out = temp / "code-native"
        c_out: dict[str, Path] = {}
        java_classes = temp / "java-classes"
        go_env = os.environ.copy()
        go_env["GO111MODULE"] = "off"
        go_sources: dict[int, Path] = {}
        go_outputs: dict[int, Path] = {}
        source = (HERE / "sum_squares.go").read_text()
        for index in range(args.compile_runs):
            go_sources[index] = temp / f"sum-squares-go-{index}.go"
            go_sources[index].write_text(f"{source}\n// build sample {index}\n")
            go_outputs[index] = temp / f"sum-squares-go-{index}"
        go_warmup_source = temp / "sum-squares-go-warmup.go"
        go_warmup_source.write_text(source)

        # Warm the standard-library dependencies used by this program before
        # timing. Each sample changes a source comment, forcing the main package
        # to rebuild while keeping those cached dependencies reusable.
        checked(
            go + [
                "build", "-trimpath", "-o", str(temp / "sum-squares-go-warmup"),
                str(go_warmup_source),
            ],
            REPO,
            env=go_env,
        )

        compile_builders = {
            "code build --release": lambda index: code + [
                "build", str(HERE / "sum_squares.code"), "--release", "-o",
                str(temp / f"code-native-{index}"),
            ],
            "javac --release 26": lambda index: javac + [
                "--release", "26", "-d", str(temp / f"java-classes-{index}"),
                str(HERE / "SumSquares.java"),
            ],
            "rustc --edition 2024 -C opt-level=3 -C target-cpu=native": lambda index: rustc + [
                "--edition", "2024", "-C", "opt-level=3", "-C", "target-cpu=native",
                str(HERE / "sum_squares.rs"), "-o", str(temp / f"sum-squares-rust-{index}"),
            ],
            "go build -trimpath (default optimizations)": lambda index: go + [
                "build", "-trimpath", "-o", str(go_outputs[index]), str(go_sources[index]),
            ],
        }
        for optimization in ("-O2", "-O3"):
            label = f"GCC {optimization} -march=native"
            compile_builders[label] = lambda index, optimization=optimization: cc + [
                "-std=c17", optimization, "-march=native",
                str(HERE / "sum_squares.c"), "-o",
                str(temp / f"sum-squares-{optimization[1:]}-{index}"),
            ]
        compile_samples: dict[str, list[float]] = {}
        for label, build_command in compile_builders.items():
            compile_samples[label] = []
            for index in range(args.compile_runs):
                started = time.perf_counter()
                checked(
                    build_command(index),
                    REPO,
                    env=go_env if label.startswith("go build") else None,
                )
                compile_samples[label].append(time.perf_counter() - started)

        # Retain the last compiler output for each implementation.
        code_out = temp / f"code-native-{args.compile_runs - 1}"
        c_out = {
            optimization: temp / f"sum-squares-{optimization[1:]}-{args.compile_runs - 1}"
            for optimization in ("-O2", "-O3")
        }
        java_classes = temp / f"java-classes-{args.compile_runs - 1}"
        rust_out = temp / f"sum-squares-rust-{args.compile_runs - 1}"
        go_out = go_outputs[args.compile_runs - 1]

        # Control the run cache independently of the caller's configuration.
        # Cold samples each get a new directory; warm samples share an untimed
        # build. Directory setup is outside timing, compilation is inside it.
        # Read by the programs built too: each asserts its answer.
        os.environ["CODE_TEST"] = "1"
        code_env = os.environ.copy()
        code_env.pop("CODE_RUN", None)
        code_env["CODE_CACHE"] = "1"
        code_env["CODE_CACHE_DIR"] = str(temp / "code-run-warm")
        run_command = code + ["run", str(HERE / "sum_squares.code")]
        checked(run_command, REPO, env=code_env)
        if not any((temp / "code-run-warm" / "run").glob("*")):
            raise RuntimeError("code run did not populate its native run cache")

        modes = {
            "code run (cold cache)": run_command,
            "code run (warm cache)": run_command,
            "code run --interpret (interpreter)": run_command + ["--interpret"],
            "code build --release (native)": [str(code_out)],
            "C (GCC -O2 -march=native)": [str(c_out["-O2"])],
            "C (GCC -O3 -march=native)": [str(c_out["-O3"])],
            "Java 26 (HotSpot default)": java + ["-cp", str(java_classes), "SumSquares"],
            "Python (CPython)": python + [str(HERE / "sum_squares.py")],
            "JavaScript (Node.js/V8)": node + [str(HERE / "sum_squares.js")],
            "Rust (rustc -C opt-level=3)": [str(rust_out)],
            "Go (go build; default optimizations)": [str(go_out)],
        }
        samples: dict[str, list[float]] = {name: [] for name in modes}
        memory_samples: dict[str, list[int]] = {name: [] for name in modes}
        order_rng = random.Random(20261009)
        for run_index in range(args.runs):
            order = list(modes)
            order_rng.shuffle(order)
            for name in order:
                run_env = None
                if name.startswith("code run"):
                    run_env = code_env.copy()
                    if name == "code run (cold cache)":
                        cold_cache = temp / f"code-run-cold-{run_index}"
                        cold_cache.mkdir()
                        run_env["CODE_CACHE_DIR"] = str(cold_cache)
                result = checked([str(peak)] + modes[name], REPO, env=run_env)
                marker, elapsed, rss = result.stderr.splitlines()[-1].split()
                if marker != "CODE_BENCH_USAGE":
                    raise RuntimeError(f"missing measurement for {name}: {result.stderr}")
                samples[name].append(float(elapsed))
                memory_samples[name].append(int(rss))

        rows = []
        for name, values in samples.items():
            med = median(values)
            rows.append({
                "mode": name,
                "median_seconds": med,
                "min_seconds": min(values),
                "max_seconds": max(values),
                "million_iterations_per_second": TOTAL_ITERATIONS / med / 1_000_000,
                "median_peak_rss_kib": median(memory_samples[name]),
                "min_peak_rss_kib": min(memory_samples[name]),
                "max_peak_rss_kib": max(memory_samples[name]),
            })
        rows.sort(key=lambda row: row["median_seconds"])

        with (args.output_dir / "results.csv").open("w", newline="") as handle:
            writer = csv.DictWriter(
                handle, fieldnames=["mode", "run", "elapsed_seconds", "peak_rss_kib",
                                   "median_peak_rss_kib", "min_peak_rss_kib", "max_peak_rss_kib"],
                lineterminator="\n"
            )
            writer.writeheader()
            for name, values in samples.items():
                for run_index, elapsed in enumerate(values, start=1):
                    memory = memory_samples[name]
                    writer.writerow({"mode": name, "run": run_index, "elapsed_seconds": f"{elapsed:.9f}",
                                     "peak_rss_kib": memory[run_index - 1],
                                     "median_peak_rss_kib": median(memory),
                                     "min_peak_rss_kib": min(memory), "max_peak_rss_kib": max(memory)})

        report = {
            "measured_at_utc": dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds"),
            "workload": {
                "inner_iterations_per_repetition": ITERATIONS,
                "repetitions": REPETITIONS,
                "total_inner_iterations_per_process": TOTAL_ITERATIONS,
                "operation": "double-precision sum of i*i for i=0..99,999, checked each repetition",
            },
            "environment": {
                "cpu": cpu_model(),
                "architecture": platform.machine(),
                "kernel": platform.release(),
                "distribution": os_description(),
                "pinned_logical_cpu": pinned_cpu,
                "code": version(code + ["--version"], REPO),
                "code_command": code,
                "code_commit": os.environ.get("CODE_COMMIT") or checked(
                    ["git", "rev-parse", "--short", "HEAD"], REPO
                ).stdout.strip(),
                "llvm": optional_version(["llvm-config", "--version"], REPO),
                "c_compiler": version(cc + ["--version"], REPO),
                "java_runtime": version(java + ["-version"], REPO),
                "java_compiler": version(javac + ["-version"], REPO),
                "python_runtime": checked(
                    python + [
                        "-c",
                        "import platform; print(platform.python_implementation(), platform.python_version())",
                    ],
                    REPO,
                ).stdout.strip(),
                "javascript_runtime": checked(
                    node + [
                        "-p",
                        "process.version + ' (V8 ' + process.versions.v8 + ')'",
                    ],
                    REPO,
                ).stdout.strip(),
                "rust_compiler": version(rustc + ["--version"], REPO),
                "go_toolchain": version(go + ["version"], REPO),
                "code_compile_command": "code build --release (LLVM optimization level -O2)",
                "c_compile_commands": [
                    "gcc -std=c17 -O2 -march=native",
                    "gcc -std=c17 -O3 -march=native",
                ],
                "java_compile_command": "javac --release 26; HotSpot default runtime settings",
                "rust_compile_command": "rustc --edition 2024 -C opt-level=3 -C target-cpu=native",
                "go_compile_command": "GO111MODULE=off go build -trimpath (default compiler optimizations)",
            },
            "timed_runs_per_mode": args.runs,
            "compile_runs_per_compiler": args.compile_runs,
            "compile_samples_seconds": compile_samples,
            "samples_seconds": samples,
            "samples_peak_rss_kib": memory_samples,
            "summary": rows,
            "notes": [
                "Process startup is included in every runtime measurement; prebuilt modes exclude their separate ahead-of-time build time.",
                "code run (cold cache) uses an empty CODE_CACHE_DIR for every timed launch, including compilation and native execution. Cache directory setup is outside timing; the OS file cache is not cleared.",
                "code run (warm cache) reuses a separate cache populated by one untimed launch; each timed launch includes cache validation and native execution. CODE_RUN is unset and CODE_CACHE=1 for both native source-run modes.",
                "code run --interpret includes source parsing and register-bytecode lowering, with typed number operations. Python generates CPython bytecode during the run; Node/V8 parses and may JIT-compile JavaScript during the run.",
                "Go, Rust, C, Java, and code native run prebuilt artifacts; their ahead-of-time compile/build times are measured separately. Java runs prebuilt JVM bytecode, and HotSpot's runtime JIT work remains part of its run time.",
                "Go runs a prebuilt binary. An untimed build warms the cache for this program's standard-library dependencies; each timed Go build changes only a source comment so the main package is rebuilt while those dependencies can be reused.",
                "Each timed launch runs through a tiny C fork/exec/wait4 wrapper, avoiding Python's inherited RSS floor. Its monotonic timer surrounds fork/exec/wait, excluding wrapper startup; Linux ru_maxrss is recorded in KiB. RSS is the largest resident process including waited descendants, not the sum of simultaneous process-tree memory or allocated bytes.",
                "The configured CODE_BIN is the CLI being measured. A release uses an LLVM-free code launcher beside code-driver: valid warm runs check input metadata then exec without parsing or loading LLVM. Cold builds and interpreted runs still enter the full driver; Unix native runs exec rather than keeping a waiting driver resident. Peak RSS includes transient startup, including compiler descendants on cold builds.",
                "One workload is a useful data point, not a universal language ranking.",
                "Python uses float (IEEE 754 binary64) values; its process startup, source parsing, and bytecode generation are included in run time.",
                "JavaScript uses Number values (IEEE 754 binary64) in Node.js/V8; process startup, source parsing, and any JIT work are included in run time.",
                "Rust uses f64 values and a rustc release optimization level of 3, targeting the local CPU.",
                "Go uses float64 values and the Go toolchain's default compiler optimization settings; go build process startup is included in its separate build measurement.",
            ],
        }
        (args.output_dir / "results.json").write_text(json.dumps(report, indent=2) + "\n")

        print(f"CPU: {report['environment']['cpu']}")
        print(f"Pinned logical CPU: {pinned_cpu if pinned_cpu is not None else 'no'}")
        print(f"Workload: {TOTAL_ITERATIONS:,} inner iterations per process; {args.runs} timed runs")
        print("\nMode                                      Median (s)   Range (s)       M iter/s   Build median (s)")
        compile_labels = {
            "code build --release (native)": "code build --release",
            "C (GCC -O2 -march=native)": "GCC -O2 -march=native",
            "C (GCC -O3 -march=native)": "GCC -O3 -march=native",
            "Java 26 (HotSpot default)": "javac --release 26",
            "Rust (rustc -C opt-level=3)": "rustc --edition 2024 -C opt-level=3 -C target-cpu=native",
            "Go (go build; default optimizations)": "go build -trimpath (default optimizations)",
        }
        for row in rows:
            compile_label = compile_labels.get(row["mode"])
            if compile_label:
                compile_value = f"{median(compile_samples[compile_label]):.3f}"
            elif row["mode"] == "Python (CPython)":
                compile_value = "bytecode in run"
            elif row["mode"] == "JavaScript (Node.js/V8)":
                compile_value = "parse/JIT in run"
            elif row["mode"] == "code run (cold cache)":
                compile_value = "build in run"
            elif row["mode"] == "code run (warm cache)":
                compile_value = "cached build"
            else:
                compile_value = "bytecode in run"
            print(
                f"{row['mode']:<41} {row['median_seconds']:>8.3f}    "
                f"{min(samples[row['mode']]):.3f}–{max(samples[row['mode']]):.3f}    "
                f"{row['million_iterations_per_second']:>8.2f}        {compile_value}"
            )
        print(f"\nRaw samples: {args.output_dir / 'results.csv'}")
        print("\nPeak resident memory (MiB; median and range per launch):")
        for row in sorted(rows, key=lambda row: row["median_peak_rss_kib"]):
            print(f"{row['mode']:<41} {row['median_peak_rss_kib'] / 1024:.2f} "
                  f"({row['min_peak_rss_kib'] / 1024:.2f}–{row['max_peak_rss_kib'] / 1024:.2f})")
        print(f"Full report: {args.output_dir / 'results.json'}")


if __name__ == "__main__":
    main()
