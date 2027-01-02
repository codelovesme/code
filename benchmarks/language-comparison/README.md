# One loop over numbers, in seven languages

The sum of the squares from 0 through 99,999, one hundred times, checked after
each: ten million rounds of the inner loop with double-precision numbers. It is
Code's best case. It says nothing about allocation, input and output, or other
kinds of programs; [`workloads/`](../workloads/README.md) measures more of them.

There are two groups, never ranked together:

- **Built before the clock starts:** `code build --release`, C, Java, Rust and Go.
- **Started from the source:** `code run` with an empty and with a filled cache,
  `code run --interpret`, Python, and JavaScript on Node.js. What each needs to
  get ready is in its time.

```sh
CODE_BIN=/path/to/code benchmarks/language-comparison/run.py --output-dir /tmp/comparison
```

It needs Python 3.10, GCC, a Java 26 JDK, Node.js, `rustc` and Go, on Linux. Use
the `code` of a release, or `target/release/code-launcher` beside
`target/release/code`: the small front is what a warm run uses. `CC`, `JAVA`,
`JAVAC`, `PYTHON`, `NODE`, `RUSTC` and `GO` name other tools, `--runs` and
`--compile-runs` the number of samples, and `CODE_COMMIT` the revision `code` was
built from when that is not the checkout's.

## What is timed

- Seven launches of each, and five of each compiler, which is a table of its own.
  Starting the process is included.
- **An empty cache** means a new `CODE_CACHE_DIR` for each launch: building,
  writing the cache and running are all in the time. It does not empty the
  system's own file cache. **A filled cache** is made by one launch outside the
  time.
- C is built with `-O2 -march=native` and `-O3 -march=native`, Rust with
  `-C opt-level=3 -C target-cpu=native`, Go and Java with their defaults. A Go
  build before the clock fills its cache of the standard library.
- `peak.c` starts each program and reads the largest resident memory from
  `wait4`. That is the largest process of the launch, not the sum of them, and it
  is memory in use, not memory asked for.
- The runner keeps to one processor; `--no-pin` turns that off.

`results.csv` has every launch, and `results.json` the medians, ranges and the
versions of the tools.
