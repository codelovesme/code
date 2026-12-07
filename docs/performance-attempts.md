# Performance attempts

Every attempt to make Code faster, **kept or not**, so nobody tries a
rejected idea again blind (the owner, 2026-12-07). Read this before trying
an optimisation; add a line after measuring it, whatever the result.

Each line: what was tried, what it measured, **kept** / **rejected** /
**stopped**, and where the detail is. Numbers are as measured then; later
changes moved many baselines.

## Compiled code (`codegen.rs`, `runtime.c`)

| Date | Attempt | Measured | Outcome | Detail |
|---|---|---|---|---|
| 2026-10-11 | Plain `double`/`i1` for expressions and variables that only hold a number or boolean (`kinds.rs`, `mem2reg`) | sum_squares 0.28 s → 0.018 s (C 0.011 s); Aquarium frame no change | **kept** | ticket 113, AGENTS.md "Plain numbers" |
| 2026-10-11 | In-line tag checks on boxed operands **everywhere** | Aquarium wasm +27%, build 4× slower; lean version +5% wasm, build +⅓, no frame gain | **rejected** | AGENTS.md "Plain numbers" |
| 2026-10-11 | In-line `code_number` writes at every assignment | +10% wasm for one call saved | **rejected** | AGENTS.md "Plain numbers" |
| 2026-10-11 | Borrowed field / element reads (no copy for a read-only use) | spectral_norm 5× → 3× C | **kept** | ticket 120 |
| 2026-10-11 | In-place growth for `+=` on lists, text, objects (`code_add_into`), kept text length | binary_trees 500× → 8× C, string_build 12× → 3× C | **kept** | ticket 121, AGENTS.md "Growing a value in place" |
| 2026-10-11 | In-line reads (field slots, numeric indexes, likely numbers) everywhere vs **only inside loops** (`Gen::hot`) | Aquarium wasm 1,052K → 936K, workloads no slower | **kept: loops only** | AGENTS.md |
| 2026-10-11 | Counting handlers a loop emits to as "hot" too | Aquarium wasm 1,102K | **rejected** | AGENTS.md |
| 2026-10-11 | instcombine / simplifycfg / early-cse after mem2reg | 3% faster, +2 s build | **rejected** | AGENTS.md |
| 2026-10-11 | Loop versions (fast with in-line checks, generic after a failed check) + release optimizer | points, spectral_norm fewer re-checks | **kept** | ticket 122 C.1, AGENTS.md |
| 2026-10-12 | Kinds fixed by first assignment (type change is an error) | enables the above for more variables | **kept** | ticket 122 A.4 |
| 2026-10-14 | 16-byte values (from 80) | — | **kept** (v2.15.0) | ticket 122 C.2 |
| 2026-10-14 | Packed storage: numeric lists / all-number records as 8-byte doubles, guarded packed reads | set_parts, shapes SIGSEGV compiled; binary_trees +25%, string_build +62%, dictionary SIGSEGV | **stopped** | ticket 122 "C.3 packed-storage prototype stopped" |
| 2026-11-06 | Read-only iteration without record copies (two candidates) | ASCII +46% (1st); large −1.3%, nearest −6% (2nd), below the 10% gate | **rejected** | benchmarks/readonly-iteration |
| 2026-11-07 | Checked Number+Number shortcut at the top of `code_add_into` | threshold −29%, snapshots −35% | **kept** | benchmarks/numeric-accumulation |
| 2026-11 | Text slices: one UTF-8 walk for both bounds; word-at-a-time continuation-byte counting | document_1m 510 ms → 178 ms | **kept** | #79, #80, benchmarks/document-profile |
| 2026-12-07 | `loop x over list`: element copied in line (16 bytes) when neither it nor the loop variable holds a heap block; `code_iter_at` otherwise | snapshots 227 → 144 ms | **kept** | `Gen::gen_iter_at` |
| 2026-12-07 | `name += piece` inside a loop: two numbers added in line, `code_add_into`/`code_add_take` otherwise | snapshots 144 → 107 ms (C COW 37 ms); 2.65 G → 0.74 G instructions; workloads unchanged (spectral_norm −7%, within noise); Aquarium wasm 891K → 898K, build time the same; tests 358/358 | **kept** | `Gen::gen_add_into` |
| 2026-12-07 | Text slices find character boundaries eight bytes at a time (`seek_char`); `length` reads the kept byte length instead of `strlen` | document_1m 194 → 130 ms | **kept** | `runtime.c` `seek_char` |
| 2026-12-07 | `value[from, length)` compiled to `code_slice_to_end`: a text's byte count stands in for its character count, and a seek whose remaining bytes cannot hold the characters asked for answers the end at once | document_1m 130 → 101 ms (C 41 ms); instructions 1.98 G → 0.44 G; workloads unchanged; Aquarium wasm +0.04%; error messages identical; tests 358/358 | **kept** | `tests/slice_to_end.code` |
| 2026-12-07 | `total += x` where `infer.rs` finds `x` only ever a number or null: `total` classed a plain number (`kinds::of_program_reading`), **alone** | snapshots 108 → 108 ms; instructions 0.74 G → 0.64 G | **no effect alone** | `total` sat in a stack slot: the loop's slow path calls `code_add`, every xmm register is caller-saved, so LLVM spilled it on every turn |
| 2026-12-07 | Branch weights saying a fast version's `bail` and `elementheld` sides are rare (`mark_rare_paths`), **alone** | snapshots 106 → 108 ms | **no effect alone** | nothing plain to keep in a register yet |
| 2026-12-07 | Both together | snapshots 107 → 64 ms (C 40 ms); spectral_norm 193 → 158 ms (C 158 ms); points 2.1 → 1.9 ms; others unchanged; document_1m 100 ms; Aquarium wasm 898K → 884K; null errors identical; tests 358/358 | **kept** | `tests/checked_number_add.code` |

| 2026-12-07 | `stack = stack[0, length - 1)` compiled to `code_drop_last`: the last element let go in place, no bounds built (`length`, two numbers, `code_slice_into` otherwise) | binary_trees instructions 88 M → 80 M (−9%), time 10.5 → 10.0 ms (C 3.4 ms; within this machine's noise); other workloads and Aquarium wasm unchanged; errors identical; tests 359/359 | **kept** (small) | `tests/drop_last.code` |
## What is left after 2026-12-07

snapshots' inner loop now keeps `total` in a register (64 ms, C 40 ms).
What remains is reading 16-byte slots where C reads 8-byte doubles, the
tag and heap checks, and copying each element into `x`'s slot. Storing
lists packed (C.3) is what crashed before, so not that.

document_1m after 2026-12-07: 92% of what is left is `memcpy` — each edit
copies the 1 MiB tail twice (the slice, then the join), C once. Closing that
needs a slice that shares its source's bytes instead of copying them (a
string view), which is a value-model change: design it first, it is not a
quick runtime tweak.

binary_trees after 2026-12-07: malloc and free cost the same as C's (~370
instructions a node). Code spends ~650 more, spread over a dozen runtime
calls (object template ~100, appends ~100, release ~80, copies, moves,
index reads), so no single fix is large. The largest is that every object
copies its key names into its own block; sharing the program's static keys
would break the `[slots][key pointers][key chars]` layout that in-place
growth and the module runtimes rely on — a value-layout change, design
first.
