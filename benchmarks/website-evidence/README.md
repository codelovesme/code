# The numbers on the website

Every number on the [comparison](https://code.codeloves.me/compare.html) comes
from a report in `results/`, measured with one published release of Code on one
fresh machine. [`site/README.md`](../../site/README.md) says how the page takes
them.

## Measure again

Run the workflow **Measure current public website release**
(`.github/workflows/website-current-release.yml`). It downloads the release that
the manifest in `releases/` names, checks the files against it, builds every
program and then measures one after another on one processor: 485 samples of 35
entries here, and 300 of 20 entries of
[`history-pilot/`](../history-pilot/README.md). Check the result before you keep
it:

```sh
python3 benchmarks/website-evidence/verify_current.py DOWNLOADED \
  --release-manifest benchmarks/website-evidence/releases/v2.40.0.json
```

That compares every sample with the report, computes the medians again, and
checks that the programs are the ones in this folder, so do it before changing
one of them.

To try the programs on your own machine without measuring, add `--smoke-only` to
`run.py`. To measure there, leave it out: the runner refuses a changed checkout,
or a compiler or test running beside it.

## What is measured

- **Built programs:** the loop over numbers, the five of
  [`workloads/`](../workloads/README.md), and `snapshots`. Starting, computing,
  checking the answer and giving the memory back are in the time; building is not.
- **From the source:** the loop with an empty and with a filled cache,
  interpreted, in Python and in Node.js. Two of the workloads are interpreted
  too.
- **Building:** `code build --release`, GCC and Rust. Their memory is the
  compiler's and is not ranked with that of programs.

Programs start 15 times and compilers 5, in an order that is mixed the same way
each time. `snapshots` keeps 65 versions of a table of 128 by 4,096 numbers, one
cell changed in each: Code by itself, C and Rust with full copies and with sharing
written by hand.

## What the programs do not have in common

| Program | Code | C | Rust |
|---|---|---|---|
| `spectral_norm` | a new list in each pass | the same arrays again | new vectors |
| `binary_trees` | nested objects | nodes with two pointers, freed one by one | boxed pairs |
| `string_build` | a text that grows | a buffer and number formatting | `String` |
| `dictionary` | an object, keys in order | a fixed table | `HashMap` |
| `points` | a list of objects | an array of structures | a vector of structures |

The answers are the same and checked. The layouts are not, so these are results
of whole programs and not a ranking of languages. A machine rented by the hour
does not promise a fixed speed. Memory is the largest resident size of a process:
not what was asked for, and not a sum.
