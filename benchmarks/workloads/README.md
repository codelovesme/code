# Workloads: Code against C and Rust beyond one loop

[`language-comparison/`](../language-comparison/README.md) measures one loop over
numbers. These five measure what programs spend their time on: lists, nested
objects, text and computed keys, with the same algorithm in Code, C and Rust.
Every program checks its own answer.

| Workload | What it exercises |
|---|---|
| `spectral_norm` | numbers read from lists, a list built in each pass |
| `binary_trees` | nested objects, built from the leaves up and walked with a stack |
| `string_build` | a text that grows one piece at a time |
| `dictionary` | an object changed under computed keys |
| `points` | a list of `{ x, y, vx, vy }` moved step by step, as a game does |

C and Rust use the types a person would choose there; Code has one list and one
object. How values are laid out, shared and found is part of what is measured.

```sh
CODE_BIN=/path/to/code benchmarks/workloads/run.py --output-dir /tmp/workloads [--runs 5] [workload …]
```

The runner keeps to one processor unless `--no-pin` is given, mixes the order of
the languages in the same way each time, and writes every launch to `results.csv`
and the medians to `results.json`. Starting the process is included, and is most
of the time of the shortest programs.
