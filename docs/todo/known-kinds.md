# Checks the compiler already knows the answer to

Design note, 2026-12-08, after the last-read moves (PR #107 item 12)
showed what is left of binary_trees. Measured on that PR's compiler,
release builds, depth 12 × 200 trees.

## Today

| | Code | C |
|---|---|---|
| whole program | ~80 ms | ~55 ms |
| building the trees (release included) | ~56 ms | ~52 ms |
| walking them (and, for C, the release walk) | ~21 ms | ~3 ms |
| instructions a node in the walk | ~120 | ~10 |
| L1 misses, whole program | 8.1 M | 3.5 M |

Building is near C. The walk is not, and it is no longer the cache: the
full program misses no more often than the build alone. It is the
instructions. One step of the walk:

```
if stack = [], break
node = stack[length - 1]
stack = stack[0, length - 1)
total = total + 1
if node.l ≠ null
    stack += node.l
    stack += node.r
```

compiles, in the loop's fast version, to about 160 instructions for an
inner node and 75 for a leaf. Counted from the disassembly:

| what | a step | known in advance? |
|---|---|---|
| `stack` is a list, on the heap, held alone | 4 times (take, drop, two appends), ~6 each | yes, after the first |
| `node` is an object of shape `{ l, r }` | 3 times (`node.l ≠ null`, `node.l`, `node.r`), ~8 each | yes, after the first |
| `+=` first tries adding two numbers | twice, ~6 each | yes: `stack` is a list |
| has a runtime call failed (`code_failed`) | ~6 times, 2 each | yes, where nothing was called |
| reload a variable's slot from memory | most reads | where nothing could change it |
| the work itself: move, append, room check, free | ~40 | — |

LLVM cannot remove the repeats. Every variable is a slot in memory, the
heap stores in between go through untyped pointers, so for all LLVM knows
an append into `stack`'s block changed `node`'s slot. The compiler knows
better: a local's slot changes only when the program assigns it, or when
its address is handed to a runtime call that writes it.

## The change, in three stages

Each stage stands alone, is measured on its own, and goes in the
performance log kept or not.

### Stage 1: facts that last until the variable is written

Inside one loop's fast version, a check that passed stays true until the
variable is written. In a fast version a failed check already leaves for
the generic version, so after a check nothing joins back in that did not
pass it.

- Codegen keeps a table: variable slot → what is known (a list held alone,
  with its block pointer and length; an object of shape S, with its block
  pointer).
- A check consults the table first. A fact found is used with no
  instructions. A check that passes adds its fact.
- Writing the slot forgets its facts. That means assigning it, any
  in-place change (`+=`, a set, a slice, a pop), and any runtime call
  handed its address. An emit or handler call forgets nothing: handlers
  cannot see locals, and the moves are for locals only.
- The table empties at every block boundary codegen does not control: the
  start of a loop body (the back edge), an `if` body's end, and the join
  after any slow path that is a call rather than a bail.
- The slow paths of the stack operations (take, drop, append) become bails
  in a fast version, so their facts survive. That only holds when the
  statement has changed nothing yet. The append's room check therefore
  moves before the last-read move of its piece. A full block still needs
  `code_add_take` to grow it, which is a call, after which the facts for
  `stack` are dropped.

Expected: the repeated list and shape checks go, about 40 of 160 inner-node
instructions.

### Stage 2: kinds as hints

`infer.rs` already works out every variable's kind over the whole file,
and `verify.rs` refuses a program in which one changes. A hint is used
only to choose which path to try first, never to drop a check, so a wrong
hint costs time and never correctness:

- `+=` on a variable known to be a list or a text skips the attempt to add
  two numbers.
- `code_failed` is checked only after paths that called something. A fast
  path written in line cannot fail.

Expected: another ~20 instructions a node. Wasm loses nothing, because
both remove code.

### Stage 3: trusting kinds

Only after stages 1 and 2 are measured. Since A.4, a variable's kind is
fixed and `verify.rs` enforces it, so a variable that is never null (every
assignment is a literal or an operator of its kind) and is a list *is* a
list. The tag check could go. This changes what a mistake costs: a wrong
inference would crash instead of taking the slow path. It needs:

- a list of the inferences codegen may trust, each with the reason it
  holds (`Any` and module answers never qualify);
- a debug build mode that keeps every check and asserts that a trusted
  fact held, with the fixtures run in it.

Not part of this note: object fields as plain machine values (a `{ l, r }`
as two pointers instead of two 16-byte values). That is the packed layout
(C.3) that crashed before. It is a value-model change and needs its own
design.

## What it will not do

- No benchmark patterns. Every rule here is about what a check proves and
  what can change it, and applies to any loop.
- No language change. Programs read the same and fail with the same words.
- Wasm keeps calls where calls are smaller (see "In-line reads … only
  inside loops" in the performance log). Stage 1 only removes code.

## Status (2026-12-08)

- Stage 2: done. Instructions fell 5%, but the program ran 6% slower
  until the in-line list operations' slow paths were weighted rare, so
  LLVM no longer lays the call out as the fall-through. With the weights
  it is ~2 ms faster.
- Stage 1, shapes: built, measured, then reverted (owner, 2026-12-08).
  `node` was checked once a step instead of three times: −13 M
  instructions but only ~1 ms, for ~70 lines whose mistakes would be
  miscompiles. The code is in 175d0bc4.
- Stage 1, lists: not tried, for the same reason.
- Rule since 2026-12-08: a change under 10% is weighed against the code
  it adds, and the owner decides whether it stays.

## Order of work

1. ~~Stage 1~~ (reverted) and stage 2 (kept).
2. Stage 3: not to be built. The owner's rule (2026-12-08): performance
   never at the cost of sustainability, reliability or availability. A
   skipped check that a wrong inference would turn into a crash breaks
   reliability, however good the proof. Its ceiling was measured and
   logged (points −27%, binary_trees −2.5%) so nobody needs to try it.
