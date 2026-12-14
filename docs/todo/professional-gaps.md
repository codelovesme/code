# What stands between Code and a professional language (2026-12-14)

A survey, not a plan of work: what a developer coming from Rust, Go, Elm or
TypeScript expects on day one, checked against what Code has today. Nothing
here adds to the language; each item is tooling, checking or precision.

## Already there

| Expectation | Code |
|---|---|
| One command to run, build, test | `code run`, `code build`, `code test` |
| Canonical formatter with a check mode | `code format`, `code format --check` |
| Editor support | `code-lsp` and the VS Code extension |
| Packages | `code install` / `list` / `uninstall`, a lockfile in `.code/` |
| Browser target and a playground | `--target wasm`, the site's playground |
| Seeing what a program did | `code trace`, `code replay` |
| Backends that agree | interpreter, LLVM native and wasm; every fixture runs both ways, and since 2026-12-14 `scripts/fuzz` runs random programs both ways (1,900 programs, handlers answering `Exception`, text slicing, interpolation, non-ASCII text, `loop` over objects, `∈` and object merges included, and a number-rendering sweep: no difference) |
| Memory safety of the runtime | every fixture under ASan + UBSan (see below) |

## Gaps, in order of what a newcomer meets first

1. **An error inside an `if` or `loop` points at the enclosing top-level
   statement**, not at its own line (`tests/error_locations.rs` pins this
   on purpose; `docs/todo/runtime-error-locations.md`). The first failing
   `assert` inside a loop sends a newcomer to the wrong line. Of everything
   here this is the one most worth paying for. The cost to weigh: spans on
   nested statements in the parser, and, in compiled code, a location write
   per statement, which must stay out of loops' fast versions (set it only
   on the failure path, from a per-statement table).
2. **Benchmarks on the site are for the last release** (v2.38.0). The speed
   work merged since (merge 16.5 → 7.5 ms, matrix 10.7 → 7.0 ms) shows only
   after a release is measured by the website-evidence workflow.
3. **No `code doc`.** Handlers and particles are self-describing (`code
   handlers` prints them as JSON); turning that into a page is a small step
   and is what Rust's and Elm's package pages are built on.
4. **No interactive prompt.** The playground covers trying things out in a
   browser; a terminal REPL is a convenience, not a gap anyone is blocked on.
5. **Static checking is opt-in** (`--strict`). Professional languages refuse
   before running by default. Making `--strict` the default is a policy
   decision with compatibility cost, not tooling work.

6. **Infinity and NaN get in anyway.** The README makes division by zero an
   error because "the value model is JSON, which has no way to spell
   infinity", but other roads reach it silently, the same in both modes:
   a literal past 1.8e308 (`x = 999…9`, 400 digits) is `inf`, so is
   `1e200 * 1e200`, and `inf - inf` is `NaN`; interpolated they print as
   `inf` and `NaN`, which is not JSON. The rule the README already states
   would say: an overflowing literal is a parse error, an arithmetic result
   that is not finite fails like division by zero. That is a check on every
   `+ - *` (cheap: the result is already in a register, and LLVM folds it
   where the operands are known), so it is the owner's call.

## Checked and found sound (2026-12-14)

- Interpreter and compiler agree on random programs: numbers, lists, objects,
  lists of records, grids, `loop` in all shapes, handlers, stack pops, debug
  and release builds (`scripts/fuzz`).
- The wasm build agrees with the interpreter on 500 random programs run
  under node, debug and release (`scripts/fuzz/wasm.py`).
- Number rendering agrees in both modes at the edges (0.1 + 0.2, 1/3, 1e21,
  −0, 2^53 + 1, tiny fractions).
- `code format` keeps a program's meaning and is idempotent: 150 random
  programs with mangled spacing, blank lines and comments, each formatted
  twice and run before and after. On every distinct `.code` file on the
  dev machine that parses (1,795), a second format changes nothing.
- Damaged programs (700, tokens inserted, text cut, characters swapped)
  never crash `code run`, `code build` or `code format`: each is refused
  with an error (`scripts/fuzz/crash.py`). **One bug found:** nesting
  past a few thousand levels (brackets, or a long `+` chain) ended every
  tool with a stack overflow. Fixed in #120 (refused past 128 levels);
  `crash.py` now tries such programs too, so it reports them until #120
  is merged. The same document killed the editor's server, `code-lsp`;
  with #120 it answered 500 damaged documents in a row (`scripts/fuzz/lsp.py`).
- Data nested 2,000,000 deep at run time (a loop wrapping `x = [x]`) is
  interpolated, compared, copied, written into and freed in both modes,
  with no leak: the runtime's walks do not recurse on the C stack.
- Program size: build and `code run` time were timed on programs growing
  from 5,000 to 40,000 statements, loop-body lines, list elements, object
  fields, interpolations, `if`s and handlers. Two places were quadratic:
  building (one `--> file:line:col` block per statement walked the whole
  source; #121, 40,000 lines 38.9 → 1.5 s) and checking (the whole source
  copied per unannotated handler field; #122, 8,000-line file 352 → 67 ms).
  What is left is LLVM itself on thousands of handlers, far past real sizes.
- Run-time growth: common operations were timed at 10,000–80,000 steps in
  both modes, with the interpreter as the yardstick (a compiled program
  much slower than the interpreter is a bug). Two were quadratic compiled:
  filling an object key by key (the lookup index thrown away on every new
  key; #123, 80,000 keys 32 s → 26 ms, the interpreter took 94 ms) and
  `groups[key] += [item]` (the part copied every time; #124, 40,000 items
  5.5 s → 4 ms). Writing into a value another name also holds copies it,
  which is what value semantics mean, so that stays.
- The interpreter (what the playground and the npm package run) popped a
  stack by copying the rest every time: 80,000 pops 62 s → 45 ms in #127.
  `g[k] += [item]` is still quadratic there (#124 is the compiled half).
- One message differs between the modes, found by the slice fuzzing: a
  slice with two errors at once (`n = n[null, length - 2)` on a number)
  reports the start bound interpreted and `length` compiled. Both fail;
  only which of the two errors is named differs.
- A build in one worktree could embed another worktree's C runtime when
  the two shared a target directory (`build.rs` used `env!`), so its tests
  ran against a runtime they did not change. Fixed in #125.
- `--strict` refused none of 251 random programs that run cleanly (no false
  alarms).
- Error messages for 36 mistakes a newcomer makes (other languages'
  `else`, `for`, `while`, `==`, `print()`, `;`, `'single'`, tabs, `**`, …)
  were read one by one. Nearly all say what to write instead. Two kinds
  did not: Rust's token names in "found …" (`found LBrace`, `found
  Newline`) and `1e3`/`0x10`/`1_000`, both fixed in #126.
- README said `"abc"[0]` fails; strings index by character (the README
  says so further down, and both modes do). Corrected.
- Every complete `code` block in README.md runs or fails as its text says
  (the failures are the deliberately refused ones and fragments that name
  earlier blocks' variables).
- CI on `main` is green; the recent red runs are Windows and macOS jobs on
  work-in-progress branches.
