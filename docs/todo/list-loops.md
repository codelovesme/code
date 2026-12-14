# List loops: why Code is 3–9× slower than C, and what closes it

Research note, 2026-12-14. Nothing here is built yet. The owner asked for
the largest remaining gap to C, its causes, and the best way to close it.
Every speed rule still holds: no skipped checks (not even with a proof of
our own), a change under 10% is the owner's call, and each attempt goes
into `docs/performance-attempts.md`.

## Where the gap is

Built from main + PR #114 (`join-once`), release, measured as fresh
processes. Whole program, list building included. C is `gcc -O2
-march=native`. Rust (`-C opt-level=3`, bounds checks on) is shown
because it is a safe language too.

| Program | C | Rust | Code | Code / C |
|---|---:|---:|---:|---:|
| matrix 128 (i/k/j product) | 1.2 ms | 1.2 | 10.5 | 8.8× |
| merge 65,536 (merge sort) | 2.0 | 2.5 | 16.8 | 8.4× |
| nearest 262,144 (`{x, y}` records) | 6.9 | 6.5 | 55.9 | 8.2× |
| sieve 1,000,000 (booleans) | 4.3 | 4.7 | 32.7 | 7.7× |
| weighted 262,144 (`{x, y, z}` records) | 12.8 | 13.9 | 63.5 | 5.0× |
| threshold 262,144 (numbers) | 4.5 | 7.1 | 13.3 | 3.0× |

The other workloads are now close to C: spectral_norm 1.0×, dictionary
1.1×, string_build 1.1×, binary_trees 1.3×, points 2.3×.

Rust keeps its bounds checks and stays at 1.0–1.6× C. So checking is not
what costs. The cost is how a list is stored, and the runtime calls that
remain inside loops.

`benchmarks/list-loops/run.py` prints the Code/C table.

## Causes, measured

Instruction counts are from callgrind and do not depend on machine load.
The timings were taken on a shared machine, so treat them as rough.

### 1. Runtime calls left inside the loop

| Program | Instructions, Code / C | Where they go |
|---|---|---|
| merge | 185 M / 14 M | `code_index` 24%, `code_copy` 13%, `code_number` 7%, `code_clear` 5% |
| weighted | 390 M / — | `code_copy` 34% |
| nearest | 377 M / 53 M | `code_copy` 36%, `code_object_template` 5% |
| sieve | 145 M / 15 M | `code_bool` 10%, `code_bool_value` 5%, `code_release` 4% |

- **merge:** `scratch[out] = values[a]`. A number read in line is used
  only where it is an *operand*. As the whole right side of a write,
  `values[a]` goes through `code_index`, which copies it into a temporary;
  the write then stores it and clears the temporary. Rewriting the program
  as `x = values[a]` then `scratch[out] = x` (which is in line today):
  185 M → 80 M instructions, 16.8 → 8.0 ms (8.8× → 4.2× C).
- **weighted, nearest:** `v = values[i]` with a record element is a
  `code_copy` call. That is a count raise plus the old value's release,
  ~32 instructions with the call. Emulated by reading `values[i].x`
  directly: −38 to −40% instructions, but only −12 to −15% time, because
  of cause 3.
- **sieve:** in-line element reads and writes exist for numbers only. A
  boolean element goes through `code_bool`, `code_bool_value` and
  `code_release`. Emulated with 1/0 numbers: −6% instructions, −12% time.

### 2. The slow path is inside the loop, so nothing is hoisted

A loop's generic version jumps back to the fast version's head. LLVM
therefore sees one loop that contains every runtime call of the slow
path. It cannot lift any loop-invariant load or check out of it: the
list's tag, its block pointer, its count, its shared flag, and `x`'s tag
are reloaded and rechecked on every iteration.

Tried (about 15 lines, a throwaway switch, not kept): the generic
version returns to a separate outer header, so the fast loop holds no
call.

| Program | Instructions | Time |
|---|---|---|
| matrix | −16% | 10.4 → 9.3 ms |
| threshold | −14% | ~same |
| sieve | −8% | — |
| merge | −1% | — |
| nearest | 0 | — |
| weighted | +2% | — |

The invariant loads moved out of the loop. The tests on them stayed in
(cheap, register-only), because O2 does not unswitch them.

### 3. Data size: the programs that move memory

Every list element is a 16-byte slot. C uses 8 bytes for a number and 1
byte for a boolean. A record in a list is a 16-byte slot pointing to its
own 64-byte block (header, count, two slots). In C the same record is 16
bytes inside the array.

Building takes a large share on its own. The build loop alone, timed by
itself:

| Program | Build phase | Whole program |
|---|---:|---:|
| nearest (262,144 records) | 20 ms | 55 ms (C whole: 6.6 ms) |
| weighted | 23 ms | 63 ms |
| sieve (1 M booleans) | 13 ms | 32 ms |

nearest reads ~21 MB per round where C reads 4 MB, 16 rounds. That is
bandwidth, and fewer instructions cannot fix it. This is why removing
`code_copy` saved 40% of the instructions but only 15% of the time.

### 4. A computed index is a double

`c[i * n + j]` is computed in floating point. Each read then checks that
the result is whole (`fptosi`, `sitofp`, `fcmp`) and below the count. The
loop counters are already integers after LLVM's `indvars`, but `i * n + j`
is not. Neither LLVM 17's nor LLVM 19's Float2Int removes the check in
Code's pattern. LLVM 19 does remove it in a plain C loop with integer
counters.

Per-element tag checks and 16-byte strides also mean the loop is never
vectorized. C's matrix loop is (3.8 M instructions in total, against
Code's 114 M).

## The models: what each fix is worth

Rather than build each design to find its worth, two small C programs keep
every check a Code loop has and change one thing at a time. Both are
compiled through the same LLVM as Code (17) or with clang 19.

**`benchmarks/list-loops/layout_model.c`**, today's slots against packed
storage:

| Program | Slots, double index | Packed, double index | Slots, integer index | Packed, integer index |
|---|---:|---:|---:|---:|
| matrix | 7.3 ms | 5.6 | 2.1 | 0.35 (vectorized) |
| sieve | 13–16 ms | 5.3 | — | — |
| threshold | 6.6 ms | 6.5 | — | 5.4 |

**`benchmarks/list-loops/exact_index_model.c`**, run through
`opt-17 default<O2>`. The check that an index is whole is kept, but
written so LLVM can prove it:

- Each leaf of the index is turned into an integer, with a check that it
  is whole.
- The arithmetic is done in `i64`, with overflow checks against 2^53.
  Below 2^53, double arithmetic on whole numbers is exact, so the result
  equals what the double expression gave. This is an identity, not an
  inference.

LLVM then folds the leaf checks on its integer counters and the overflow
checks within their known ranges: 7.2 → 4.4 ms (−39%), with the same
answer.

## Options

| | Change | Helps | Size | Risk |
|---|---|---|---|---|
| A1 | Element read as a write's right side, in line | merge 2× | small (codegen) | low: same fast/bail pattern as today |
| A2 | Booleans in line wherever numbers are (reads, writes, appends) | sieve ~12% | small | low |
| A3 | Record element into a variable: count raised in line, release in line when it stays > 0 | weighted, nearest ~12–15% | small | low |
| A4 | Generic version as an outer loop | matrix ~11%, threshold | ~15 lines | low; build size to check on Aquarium |
| B | Exact integer index: `xs[a * b + c]` as integers, every check kept in a form LLVM folds | matrix ~40% (model); any loop with a computed index | medium (codegen) | low: identity-based, the bail path is unchanged |
| C | Packed lists: the list block says how its elements are stored | sieve 2.5×, matrix with B to C level; less memory everywhere | large (runtime + codegen + module boundary) | the one that crashed before (C.3); needs the design below |
| D | Records stored inside their list | nearest, weighted (bandwidth) | very large, value-model change | not proposed now |

### C, done so that a missed path is slow, never a crash

The October prototype (C.3) decided storage at compile time, from a proof
about which lists stay numeric. A wrong or incomplete proof meant reading
16-byte slots that were not there (SIGSEGV in `set_parts`, `shapes`,
`dictionary`). The safer way is how JavaScript engines store arrays:

- The block header holds the storage kind: `SLOTS` (today), `NUMBERS`
  (8-byte doubles), or `BOOLEANS` (1 byte each). The header has spare
  bits next to the pool class.
- **Every** existing runtime function keeps reading 16-byte slots,
  through one accessor that first turns a packed list into slots
  (`unpack`, O(n), in place when the list is held alone). A function
  nobody updated is therefore slower, never wrong. Modules always get
  slots, so the module ABI does not change.
- Only the in-line paths (number or boolean read, write, append, length,
  `loop … over`) and a few hot runtime calls (`code_add_into` for
  `xs += n`, the list literal) know the packed forms. They check the
  header kind at run time, every time. Nothing is trusted from
  inference. In a fast loop that check is loop-invariant, so with A4
  LLVM lifts it.
- Writing a non-number into a `NUMBERS` list unpacks it first. A list
  only ever goes from packed to slots, never back (no thrashing).
- `unpack` reallocates the block, so a slot pointer into a packed list
  must never be held across a call that may unpack. `code_index_ref` on a
  packed list unpacks before it answers. This is the rule the design has
  to verify everywhere.
- wasm uses the same runtime. Aquarium's size must be measured.

## Recommendation

1. **A1–A4 first**: four small, general changes, each measured on its
   own against the 10% gate. Expected Code/C: merge ~4×, matrix ~7×,
   weighted/nearest ~3.5×/7×.
2. **B next**: the largest per line for compute-bound list loops, with
   no layout change.
3. **C after a written design** reviewed by the owner. It is what brings
   number and boolean lists near C (sieve, matrix), and it is large.
4. D is not proposed. It is what nearest and weighted would need, and it
   changes what a record value is.
