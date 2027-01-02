# Benchmarks

| Folder | What it measures |
|---|---|
| [`language-comparison/`](language-comparison/README.md) | one loop over numbers, against six languages |
| [`workloads/`](workloads/README.md) | lists, nested objects, text and keys, against C and Rust |
| [`history-pilot/`](history-pilot/README.md) | keeping 65 versions of a value, against C and Rust |
| [`website-evidence/`](website-evidence/README.md) | the numbers on the website: the programs above, with one published release, on one machine |

Every program checks its own answer. Build first, measure on a quiet machine, and
keep every sample.
