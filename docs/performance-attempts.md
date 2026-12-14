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
| 2026-12-07 | Small-block pool in `runtime.c` (free list per 16-byte size class, 64 KiB chunks, 8-byte class tag before the header; malloc above 512 bytes) | binary_trees ×100 reps 102 → 93 ms (C 35 ms); instructions 80 M → 57 M (−29%) but time only −10% | **kept** | also dictionary 6.73 → 5.95 ms, string_build 1.91 → 1.79 ms, document_1m 100 → 78 ms (fewer fresh pages: page faults 33 k → 19 k, kernel time 51 → 28 ms), snapshots 78 → 68 ms; Aquarium unchanged (wasm has its own allocator); tests 359/359 |
| 2026-12-07 | `code_blocks_add` as a plain add instead of `__atomic_add_fetch` (on top of the pool) | binary_trees ×100 93 → 87 ms | **measured only** — the counter is atomic because module threads allocate; a per-thread counter would be needed |  |
| 2026-12-07 | Experiment: C's binary_trees with nodes padded to 92 bytes, Code's object size | 35 → 38 ms | **finding** — object size is not what makes Code 3× slower | |
| 2026-12-07 | Aquarium frame, measured in Chrome (30 fish; time inside `code_event_fire` minus the page halves' time in `code_web_ask`) | old compiler 5.57 ms wasm a frame, this PR before the next line 5.42 ms; JS halves 4.2 ms | **baseline** | `globalThis.__aq` wrapper in a copy of `host.mjs` |
| 2026-12-07 | Number → text: fractions over 1024 written exactly, without the page (first version) | Aquarium wasm 5.42 → 5.23 ms | **superseded** by the next line | the frame's numbers are decimals (0.28, 0.9611), not eighths |
| 2026-12-07 | Number → text: any decimal of ≤ 15 significant digits written directly (`c / 10^k == |d|`, Clinger's fast path); the shortest-digits search, and on wasm its calls to the page, only for the rest | Aquarium wasm 5.42 → 4.22 ms a frame (−22%); calls to the page 280 → 52 a frame; 4.24 M values (random doubles included) spelled identically to before | **kept** | `tests/number_text_short.code`; `tests/wasm_events.code` now counts thirds, which still ask |
| 2026-12-07 | `mallopt` raising glibc's mmap and trim thresholds to 64 MiB (on top of the pool), so big text blocks are not handed back to the kernel | document_1m 79 → 75 ms; page faults 19 k → 18 k | **rejected** — within noise, and it changes how much memory every program keeps | |
| 2026-12-07 | Direct emits: `emit Class { … } to this` calls `_code_direct_Class(out, fields…)` with no particle built; `_code_dispatch_this` switches on the class name's hash (`code_class_hash`) instead of a `strcmp` per handler | emit micro-benchmark 151 → 87 ns; with 100 other handlers 1,189 → 88 ns; Aquarium wasm a frame event ~3.2 → ~2.3 ms (Chrome, 3×3 runs), wasm 884K → 866K; workloads unchanged | **kept** | `docs/todo/direct-emits.md` step 1 |
| 2026-12-07 | Answers kept as fields: a handler whose returns all write one shape writes the fields into its caller's slots (answers 1, no object); a `get r` read only as `r.field` keeps those slots as `r` (`kinds::Kinds::answers`) | emit micro-benchmark 87 → 31 ns (204 instructions an emit, 1,245 before step 1); Aquarium wasm a frame event ~2.35 → ~2.05 ms (Chrome, 6 runs each); wasm 866K → 892K; workloads unchanged | **kept** | `docs/todo/direct-emits.md` step 2a |
| 2026-12-07 | Emit without runtime calls on the way through: numbers stored in line into argument and answer slots, copies/nulls/clears call only for heap values, the handler owns its argument slots (no copy in, cleared on exit) | emit micro-benchmark 31 → 9.2 ns | **kept** | `docs/todo/direct-emits.md` step 2b |
| 2026-12-07 | Small handlers that emit to no handler inlined into callers (`alwaysinline`, ≤ 4 statements, no loop) | emit 9.2 → 6.8 ns native; Aquarium wasm 951K → 1,280K | **kept native only**; rejected for wasm | step 2b |
| 2026-12-07 | Handler exit: heap check in line at every slot instead of `code_clear` | native emit 8.1 → 5.2 ns; Aquarium wasm +32K (3%) | **kept native only**; wasm keeps calls | step 2b |
| 2026-12-07 | binary_trees: object literals keep the program's constant key list instead of copying keys into every object (`code_object_literal`, `code_object_template`; `grow_object_in_place` moves such an object before adding a key) | depth 16: 910 → 845 M instructions, LL misses 4.9 → 2.7 M; 285 → 225 ms | **kept** | a `{ l, r }` 112 → 80 bytes |
| 2026-12-07 | binary_trees: a block's pool class in its header (`rc` 32 bits + `pool_class`) instead of an 8-byte tag in front of it | depth 16: LL misses 2.7 M → 236 K; 225 → ~185 ms | **kept** | a `{ l, r }` 80 → 64 bytes, one cache line; codegen reads the count as an i32 |
| 2026-12-07 | binary_trees: each pool size class carved from its own 64-byte-aligned chunks, so every 64-byte block sits on one line | depth 16 within noise (178 vs 185 ms) | **rejected** | |
| 2026-12-07 | binary_trees: an object literal's fields written into its scratch with no call (`hand_value_bare`: numbers and nulls stored, temporaries moved, elements and fields read in place and their count raised in line) | depth 16: 837 → 700 M instructions; in-cache tree 93 → 78 ms | **kept** | was nine calls a node |
| 2026-12-07 | binary_trees: the live-block count (an atomic add on every allocation and free) only under `CODE_CHECK_LEAKS`; release's loop reads the block pointer once and grows its stack only when full; a malloc'd block's size kept in its header (no `malloc_usable_size` per append) | depth 16: 700 → 624 M instructions; in-cache tree 78 → 61 ms | **kept** | the atomic was the larger part of the time |
| 2026-12-07 | binary_trees: `stack += node.l` copies the field into its temporary in line (no `code_copy`); `room_for`'s has-room check and the pool's free-list pop in line, the rest out of line | depth 16: 624 → 526 M instructions (C: 533 M) | **kept** | |
| 2026-12-07 | binary_trees: each pool size class carves from its own 16 KiB chunks (`pool_at[cls]`, `pool_end[cls]`), each chunk 64-byte aligned by hand (malloc + 64, rounded up; no `aligned_alloc`, for mingw) | depth 12 × 200: L1 misses 13.9 → 10.3 M; 110 → ~92 ms | **kept** | the earlier rejection was at depth 16, where the tree does not fit in cache; in cache the alignment pays |
| 2026-12-07 | binary_trees: in-line fast paths in hot code, falling back to the old call: `gen_take_last` (`stack[length - 1]`), `gen_drop_last` (`stack[0, length - 1)`), `append_in_line` (`+=`, native only: reads the room from the header's `pool_class`, unset in wasm) | depth 12 × 200: 91 → 82 ms; Aquarium wasm unchanged (928,886 B) | **kept** | helpers `alone_list`, `block_word_i32`, `list_len`, `list_slot`, `zero_value` |
| 2026-12-07 | `release_if_heap`, native only: a count above 1 is lowered in line; only the last reference calls `code_release`/`code_clear` | small gain | **kept** | |
| 2026-12-07 | Release queue: lower children's counts lazily instead of recursing | L1 misses 10.26 → 9.80 M but ~3% slower (a serial dependency chain) | **rejected** | |
| 2026-12-07 | `__builtin_prefetch` 8 elements ahead in release's loop | no change | **rejected** | |
| 2026-12-08 | Move on last read (`src/last_use.rs`): liveness by name and by part (`x`, `x.f`, `x[…]`, `length`) over a body's statements; a read after which its variable, or the part read, is not read again moves into its destination when the owner's block has no other holder at run time (`code_take_part`, in line for a field at its known slot), its place left null. Locals only; one read of the variable per statement; only where nothing after it can redo the statement. Moves at `y += x.f`, list and object literal items, and `y = x` | binary_trees depth 12 × 200: L1 misses 9.8 → 8.1 M, mispredicts 2.1 → 1.1 M; but 554 → 601 M instructions (a node now freed one at a time in the walk) and ~3% slower | **reverted** (owner, 2026-12-08: ~1% for ~600 lines) | the walk freed the tree as it went; the code is in d6a39ea5 |
| 2026-12-08 | `code_release`: a block with nothing on the heap inside is freed without the work stack | with the moves: 601 → 572 M instructions (mispredicts back to 1.9 M, L1 misses stay 8.1 M); ~80.5 → ~79.5 ms (pinned, 2 × 15 rounds); Aquarium wasm 928,886 → 929,403 B; workloads unchanged | **reverted** with the moves | only paid when nodes are freed one at a time |
| 2026-12-08 | Known kinds stage 2 (`docs/todo/known-kinds.md`): `+=` on a variable `infer.rs` knows never holds a number (`Layouts::not_numbers`), or with a list or object literal piece, skips the attempt to add two numbers; take, drop and append check for a failure only on the paths that called | binary_trees depth 12 × 200: 572 → 543 M instructions, but ~6% *slower*: LLVM laid the append's call out as the fall-through | **kept with the next line** | a hint only: the call still adds anything |
| 2026-12-08 | Branch weights on the in-line list operations' slow paths (`appendslow`, `takeslow`, `dropslow` count as rare in `mark_rare_paths`) | with stage 2: ~79 → ~77 ms (pinned, 2 × 15 rounds) | **kept** | |
| 2026-12-08 | Known kinds stage 1, shapes: in a loop's fast version an object variable's shape check is remembered until the variable is written (`shape_facts`); forgotten after an assignment to it, an `if` body that may write it, the right side of `and`/`or`, any other statement, and at each iteration's start | 543 → 530 M instructions (`node` checked once a step, not three times); ~1 ms; Aquarium wasm 929,403 → 926,143 B; workloads unchanged | **reverted** (owner, 2026-12-08: ~1% for ~70 lines whose mistakes would be miscompiles) | in 175d0bc4 |
| 2026-12-08 | `kinds.rs`: two reads `infer.rs` finds only ever hold a number or null, added (`x = p.x + p.vx`), class the variable a number, as a number beside one already did; `null + null` fails the same way | points with 20,000 steps (the loop, not process start): 1,342 → 1,222 M instructions, 117 → 108 ms (C 17 ms) | **kept** (owner, 2026-12-08: under 10%, but two lines) | `x`, `y` were 16-byte slots checked and written each step |
| 2026-12-08 | Known kinds stage 3, upper bound only: a throwaway switch made the fast versions skip every kind check (list, object, number, boolean tags at reads, field writes, and list operations; counts and bounds kept), with no proof | points, 20,000 steps: 108 → 79 ms (−27%; numbers alone −13%, lists and objects alone −12%), 1,222 → 962 M instructions; binary_trees depth 12 × 200: 77 → 75 ms (−2.5%) | **rejected** (owner's rule, 2026-12-08: no speed at the cost of reliability) | a wrong inference would crash instead of taking the slow path |
| 2026-12-08 | Browser modules' questions in binary (`runtime.c` "The question in binary", `web/runtime.mjs` `readWire`): the page turns it on with `code_web_wire(1)`, a page or runtime older than that keeps JSON; anything JSON could not carry (NaN, infinity, a raw control character, a question that is not an object) still goes as JSON so it fails the same way; lists of numbers go as aligned doubles; short texts and module names found again through a cache | Aquarium, 30 fish, headless Chrome, same build A/B (3 × 4 s each): busy time a frame 6.11 → 5.39 ms (−12%); first try without the text cache only −5%; wasm 926,451 → 931,428 B | **kept** | `tests/web_wire.rs` checks the page receives exactly what JSON gave; ~76 KB of JSON a frame, 80% numbers, was the reason |
| 2026-12-08 | `math` answered inside its own wasm: one copy of the rules in Rust (`rules`) for both halves, `libm` for the functions everywhere, the page asked only for permission (`may_answer_here`, as `Length` does); the particle readers moved from `browser_length.rs` to a shared `browser_local.rs`; `page.mjs` kept for older builds and hosts that keep math's calls | Aquarium, 30 fish, A/B (3 × 4 s): busy time a frame 5.31 → 5.00 ms (−6%); ~55 page round trips a frame gone; wasm +24.5 KB (libm ~13 KB, rules ~6 KB; formatting and panics kept out) | **kept pending the owner** (under 10%) | machine results of sin, cos, ln, exp, pow may change in the last digit (libm instead of the C library) |
| 2026-12-08 | A text's `s[i]` walks to its character with `seek_char`, the eight-bytes-at-a-time walk a range already used, instead of `char_offset`'s one character at a time; the text's byte count from its header bounds the walk | string_build with 1,000,000 numbers (two `s[i]` near the end): 68.2 → 55.1 ms (−19%; C 47.4 ms); `code_index` was 30% of its instructions | **kept** | no new code, one shared walk; long-text oracle (wide characters at shifting offsets) added to `string_index_and_range.code` |
| 2026-12-08 | `"$name"` with `name` a text shares that text (`code_copy`) instead of rendering it into a new one, in `code_text_parts` | dictionary with 2,000 passes: 155.0 → 138.3 ms (−11%; C 120.4 ms) | **kept** | four lines; the usual shape of a computed key `{ "$name" = … }` |
| 2026-12-08 | `name = name + { key = value }` with one field, when `name` holds an object: `code_add_field` puts the field in where it stands when the object is held alone, through `code_set_at`'s own last step (what `name[key] = value` does), instead of building a one-field object and merging it; a shared object, a list or anything else takes the old path (a list keeps the literal's shape) | dictionary with 2,000 passes: 137.5 → 110.2 ms (−20%; C 124 ms, most of it `snprintf`); a list grown by 20,000 one-field objects ×40, binary_trees, points: unchanged | **kept** | ~30 lines runtime, ~40 codegen (`gen_grow_by` split out, no logic copied); the apps write this shape 295 times and `name[key] = value` once. Found on the way, not caused: an object with a field name twice (`{ "$a" = 1, "$a" = 2 }`) plus that field gives `k:9,k:2` compiled when held alone and `k:9,k:9` interpreted or shared — `grow_object_in_place` (2026-10-11) replaces the first match only. Fixed the same day at the source, the owner's rule: an object has each field once (README; the parser refuses a repeated written name, `build_object` and `ObjectFields::put` let a later built name take the earlier one's place). |
| 2026-12-09 | `math` with no JavaScript half (the owner, 2026-12-09: math is a native module, nothing calls the page): `page.mjs` deleted; the wasm half includes only `browser_value.rs` (value, null, JSON reader, panic handler, split out of `browser_half.rs`) and `browser_local.rs`, so no road to the page is linked in, and asks no preflight; a class it does not have answers null, as on a machine; "has a browser half" is read from a module's Cargo.toml (its wasm32 section), not from `page.mjs`; the page half's edge cases moved to Rust tests on `rules` | no preflight call left per math question (one `code_web_ask` each before); not timed separately | **kept** | a browser program built before 2.38 asks its page for math and gets no answer from a 2.38 page: rebuild it with its host |
| 2026-12-09 | `strings` and `arrays` with no JavaScript half either, and all three pure modules (with `math`) one dispatch over `code-native` for both targets: `code-native` builds `no_std` on wasm32 with the runtime's heap as its global allocator (`code_wasm_alloc`/`_free`/`_realloc`, new in `runtime.c` under `CODE_WASM`) and its own panic handler; each module exports `<name>_code_module_*` there via `export_name`. `browser_value.rs`, `browser_local.rs`, `browser_length.rs`, the Length preflight and the guest's `canUseLocal` are gone. Found on the way: `owned_str` leaked its Rust buffer on every call (it handed the pointer to `code_str` and forgot it); it now copies through `code_str_owned` | 120,000 calls in Node (Split, Join, Upper, Sort, Contains, Floor × 20,000): 534 → 76 ms (7×). Aquarium wasm (release, all three linked) 962,044 → 1,033,762 B (+7.5%): sort 15 KB, `core::str` 8 KB, formatting 5 KB, `code-native` 5 KB; `opt-level=s` would save only 9 KB | **kept** (the owner, 2026-12-09: speed matters more than size) | edge cases the JavaScript halves checked now run on every backend (`tests/utility_edges.code`) |
| 2026-12-09 | `json` with no JavaScript half, and no serde_json: one dispatch over `code-native` whose `Parse` and `Stringify` are the runtime's own JSON reader and writer (`code_json_parse`, `code_json_text`, new in `code_abi.h`). The reader became strict first — JSON's grammar only (no leading zeros, bare points, raw control characters, `\u0000`, or anything after the value), at most 512 levels deep (a deeper particle from a page used to run the stack out), half a surrogate pair as U+FFFD. The writer escapes every control character and quotes a text on its own; the page's events, questions, answers and the trace now go through it too, which fixes answers with a `\r` (or a lone text) that the page's `JSON.parse` refused. | Node, 20,000 Stringify + Parse of a small row: 376 → 72 ms (5.2×). The wasm of a program that links json: 50,715 → 61,922 B (+11 KB; the runtime's writer and code-native). | kept |
| 2026-12-11 | Two texts that share one block are equal without reading them (`code_values_equal`: the pointers first, `strcmp` after). Texts only: a shared list or object may hold NaN, which equals nothing | config_64k 6.9 → 1.4 ms, config_4k 1.65 → 1.4 ms (2 × 80 shuffled launches); snapshots, binary_trees, dictionary, points unchanged | **kept** | one condition; 97% of config_64k's instructions were `strcmp` of a text with itself |
| 2026-12-14 | An element or field read written whole into a part (`xs[i] = ys[j]`) read in line in a loop's fast version, instead of `code_index` into a temporary, stored, cleared | merge 65,536: 185 → 74 M instructions, 16.5 → 7.6 ms (C 2.0); others unchanged | **kept** | docs/todo/list-loops.md (A1) |
| 2026-12-14 | Booleans in line in hot code: a boolean temporary as three stores (no `code_bool`), `if xs[i]` reading a boolean's flag in line (`not` keeps its call) | sieve 1,000,000: 145 → 114 M instructions (−21%), 29.4 → 27.5 ms (−7%; bound by 16-byte slots); others unchanged | **rejected** (owner: decide by complexity; 71 lines and a new condition path for 7% on boolean lists) | A2 |
| 2026-12-14 | A value read where it stands copied into a variable in line in hot code (`v = values[i]`: count raised, old value let go in line unless last) | weighted, nearest 262,144: −24% instructions, −6% / −7% time (bound by one block per record) | **kept** (owner: decide by complexity; 27 lines on existing helpers) | A3 |
| 2026-12-14 | A loop's generic version returning to an outer header, so the fast loop holds no call and LLVM lifts invariant loads | instructions: matrix −16%, threshold −14%, sieve −8%, weighted +2%; time unchanged within noise | **rejected** for now (no time gain alone; may matter once checks can be lifted, with packed lists) | A4 |
| 2026-12-14 | Exact integer index: an index of `+`, `-`, `*` over plain numbers and whole literals also worked out in `i64` (`gen_index_key`, `exact_int`), every check kept: each number whole (`trunc(f) == f`) and within ±2^53, products checked for overflow, so the integer equals the double; LLVM proves the checks on loop counters and drops them | matrix 128: 114 → 81 M instructions, 10.7 → 7.0 ms (C 1.2); others unchanged; Aquarium wasm +0.1% | **kept** | docs/todo/list-loops.md (step 2) |
| 2026-12-14 | A4 again, on top of the exact index | matrix 7.0 → 12.5 ms (+79%); threshold −2%, merge −5% | **rejected** | |
| 2026-12-14 | Packed number lists, stage A (docs/todo/packed-lists.md): a list of only numbers kept as 8-byte doubles, its storage in the block header's spare word; runtime readers and writers taught it, `ITEMS` unpacks for the rest; modules see slots only; codegen's in-line reads, writes, appends and `loop … over` branch on the storage; every fixture also run with `CODE_PACK=off` | against main: matrix 7.0 → 8.1 ms (+15%, +45% instructions), merge 7.5 → 8.3 ms (+11%), threshold +1%, spectral_norm, points, nearest, weighted 0–4% slower. At these sizes the data is in cache, and the storage branch on every read and write costs more than the bytes saved; the per-iteration checks are not lifted out of the loop (the generic version's calls share it, A4) | **rejected** for now (branch `packed-numbers`, not merged) | packed-lists.md |
| 2026-12-14 | A4 with the whole-number check of an index leaf as `sitofp(fptosi(f)) == f` instead of `llvm.trunc` (a libm call on x86-64 baseline once the counter is no longer converted to an integer) | instructions: threshold −14%, merge −9%, points −9%, sieve −8%; time: merge −5%, sieve −4%, matrix +42% (the counter stays a double in the nested loop) | **rejected** | A4 |

## What is left after 2026-12-07

Public 2.38.0 measured for the website (2026-12-10, one hosted VM, against
2.24.1's report): Code's time over C's went 2.6 → 1.2 in binary_trees, 1.7 →
1.0 in dictionary, 8.9 → 2.0 in snapshots, 4.3 → 1.7 in document_1m, 2.3 → 1.6
in spectral_norm; points stays at 2.3.

Done since (2026-12-08/09, rows above): Aquarium's page questions go in
binary (−12% a frame); `math`, `strings`, `arrays` and `json` answer inside
the wasm with no JavaScript half (the owner's call; math −6% a frame);
move on last read for binary_trees was tried and reverted (~1% for ~600
lines); known kinds stage 3 was rejected (no proof, a wrong guess crashes).
Still open below: document_1m (a string view) and binary_trees' cache misses.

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

binary_trees, measured (2026-12-07), per tree node, Code vs C: 700 vs 408
instructions (after the pool; 980 before), 445 vs 151 memory accesses,
9.4 vs 2.2 L1 misses, 1.8 vs 0.9 branch mispredicts. C's 408 are almost
all malloc and free. Not the cause: object size (padded C nodes cost +8%),
branch mispredicts (~0.4 ms of 10), malloc (the pool removes it and saves
only 10%). The cause: twelve runtime calls a node, each passing values
through memory slots — the instruction count falls with the pool but the
cycles barely do. Closing it means generating object creation, appends,
element reads and refcounts in line rather than calling for each.

binary_trees later on 2026-12-07 (commit 853e27a5): the instruction count
is C's (526 vs 533 M at depth 16) and the tree fits the last-level cache,
yet depth 16 is ~135 vs 47 ms (benchmark depth 12: 5.6 vs 3.5 ms). What
is left is the first-level cache: 8.8 vs 3.0 M misses. Code touches every
node about three times more than C. `up += { l = level[j], … }` raises the
child's count, and `level = up` lowers it again, so each node is visited
twice more while the tree is built. Pushing a child in the walk raises its
count once more. Avoiding that needs to know `level[j]` is read for the
last time, so the element can be moved rather than shared. That is an
analysis, not a runtime change: design it first. The two runtime calls of
a pop (`code_take_last`, `code_drop_last`, ~30 instructions each) could go
in line for a few percent.

Aquarium after 2026-12-07 (Chrome's JS self-profiler, 30 fish): 80% of a
frame is the `canvas` module — the particle written as JSON in wasm,
decoded and parsed in JS, then drawn. Object creation is a few percent, so
in-line object creation would not move Aquarium much. What would: sending
canvas its commands as numbers in memory rather than JSON text (a change to
the canvas module's protocol, so the owner's call), and `math` (`SinCos`,
`Sqrt`, `Floor` through a module dispatch, 13–16%).
