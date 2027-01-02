# Keeping 65 versions of a value

A value is changed 64 times, and all 65 versions are kept until each was checked
in full. Code shares what did not change by itself; C and Rust are measured both
with a full copy of each version and with sharing written by hand (counts in C,
`Rc` and `make_mut` in Rust).

| Case | Sections | Text in each | Each version |
|---|---:|---:|---|
| `config_4k` | 64 | 4,096 characters | sets the flag of another section |
| `config_64k` | 64 | 65,536 characters | sets the flag of another section |
| `document_64k` | 1 | 65,536 characters | replaces the next `a` by a `b` |
| `document_1m` | 1 | 1,048,576 characters | replaces the next `a` by a `b` |

The first two are the good case for sharing: the text is never touched. In the
last two the text itself changes, so every version has to copy it.

The five programs give the same versions, not the same instructions. Code cuts
and joins the text; C and Rust change a byte of a copy. Starting, making the
first value, the changes, the checks and giving the memory back are all in the
time. Memory is the largest resident size of the process.

```sh
python3 benchmarks/history-pilot/run.py --code /path/to/code \
  --release-manifest benchmarks/website-evidence/releases/v2.40.0.json \
  --output-dir /tmp/history --smoke-only
```

`--smoke-only` builds and checks all of them and measures nothing. Without it each
of the 20 programs is started 15 times, in a mixed order, on one processor.
`verify.py` computes the medians again from the samples.
