# Packed lists: numbers in 8 bytes, booleans in 1

Design, 2026-12-14. Step 3 of `docs/todo/list-loops.md`. Nothing here is
built. Two decisions are the owner's (marked **Owner**).

## Why

After steps 1 and 2, the list programs that remain far from C are bound by
how much memory they touch. Every list element is a 16-byte slot. C uses
8 bytes for a number and 1 byte for a boolean.

The C models (`benchmarks/list-loops/layout_model.c`) keep every check Code
makes and change only the storage:

| Program | 16-byte slots | Packed |
|---|---:|---:|
| sieve 1,000,000 (booleans) | 13–16 ms | 5.3 ms |
| matrix 128, integer index (step 2) | 2.1 ms | 0.35 ms (LLVM vectorizes it) |

Today, compiled: sieve 29 ms (C 4.3), matrix 7.0 ms (C 1.2). Records in
lists (nearest, weighted) are not helped: each record is a block of its
own, and changing that changes what a record is.

## What does not change

- **The language.** Same programs, same answers, same error words.
- **The interpreter.** It has its own value model; this is the compiled
  runtime's storage only.
- **No check is skipped and nothing is trusted from inference.** Whether a
  list is packed is read from the list itself, at run time, every time.
  This is how JavaScript engines store arrays.

## The rule that keeps it safe

The October prototype (C.3) decided storage at compile time from a proof.
A wrong proof read slots that were not there, and the program crashed.

Here, any code that does not know about packed lists gets 16-byte slots,
because it asks for them through one function, and that function converts
a packed list first. **A path nobody updated is slower, never wrong.**
Only the paths that are updated on purpose read the packed form.

## Representation

- A list's block header has a spare word. For strings it holds the length,
  for objects the shape; for lists it is unused. It becomes the list's
  **storage**: `SLOTS` (0, today's form), `NUMBERS` (8-byte doubles) or
  `BOOLEANS` (1 byte each).
- An empty list has no block. It becomes packed when its first element
  arrives (`xs += 5` on `[]`), or when a list literal is all numbers or all
  booleans.
- A packed list holds only its kind. Writing anything else into it (a
  text, null, a list) converts it to `SLOTS` first, in place when it is
  held alone, copied when it is shared, as writes already do. A list
  only ever goes from packed to slots, never back.

## Runtime (`runtime.c`)

About 150 places read list elements today: 52 `ITEMS`, 83 `LEN`, 23
`list->len` and 9 `list + 1`. They split into three groups:

1. **Readers** that only look at an element: equality, text rendering,
   JSON, `code_index`, iteration, the web wire. They switch to
   `list_get(v, i, &scratch)`, which answers the slot, or for a packed
   list fills `scratch` with the number or boolean (no heap, nothing to
   release). Nothing is converted, so a shared list is never touched.
2. **Writers and pointer holders**: `code_set_at`, `code_index_ref`
   (which answers a pointer into the list), sorting in place, growth.
   They call `list_slots_mut(v)`, which converts a packed list to slots
   when they need a slot. They already own the list (`own_level`), so
   converting changes only their copy.
   - `code_index_ref` already takes a scratch slot. For a packed list it
     answers the scratch, filled; it does not convert.
3. **Fast paths taught on purpose**: append (`code_add_into`,
   `code_add_take`), list literals, `length`, drop last, slicing a packed
   list (it stays packed), equality of two `NUMBERS` lists (`memcmp` is
   not enough because of NaN and -0, so a loop), and the web wire (it
   already sends lists of numbers as aligned doubles).

Release: a packed list holds nothing on the heap, so its release is one
free, with no walk over its elements. sieve today walks a million slots at
exit.

## Codegen (`codegen.rs`)

Today the in-line paths answer a *pointer to the element's slot*
(`number_index`, `shaped_slot`, `list_slot`, `gen_iter_at`), and a
number is then loaded from it. A packed element has no slot. So:

- **Number reads** (a site `infer` marks as only numbers, `Layouts::numbers`)
  get a read that answers the double itself. It checks the list's tag and
  block, then its storage:
  - `NUMBERS`: the double at `items + 8i`;
  - `SLOTS`: the element's tag, then the double at `items + 16i + 8`;
  - anything else: the slow side, or bail in a fast version.

  The phi joins doubles, not pointers, which LLVM handles far better.
  This replaces `number_index` for those sites; other sites keep it, and
  it bails on a packed list.
- **Number writes** (`shaped_write`, the step 1 element moves): the same
  branch on storage, a store of 8 or 16 bytes.
- **Appends in line** (`append_in_line`): a number into a `NUMBERS` list,
  8 bytes. Anything else calls, as now.
- **`loop x over xs`**: `gen_iter_at` reads the double for a `NUMBERS`
  list.
- **Booleans** the same way, at stage B.

In a loop's fast version the storage check is the same each iteration.
Whether LLVM lifts it decides whether matrix vectorizes; A4 showed that
this needs care, and it will be measured.

## The module boundary (**Owner**)

Modules read lists as 16-byte slots through `code_abi.h`, compiled into
each module. A packed list handed to a module as it is would be misread.

- **M1, no ABI change (recommended).** Before a particle goes to a
  module, the runtime looks through it. Where it finds a packed list, it
  hands the module a copy with slots, built only along the paths that
  hold one; a particle with none goes as it is. Cost: one walk of each
  particle sent to a module, plus a copy of any packed list in it.
  Results coming back are already deep-copied (`code_native_copy_in`).
- **M2, ABI 3.** `code-native` learns the packed forms; every module,
  every `.so` / `.a` app and the euglena host are rebuilt, like C.2's
  ABI 2. No walk, no copy, but a breaking release.

M1 first. M2 only if the walk shows up in a real app's measurements.

## Proving it: two modes

The runtime reads `CODE_PACK=off` (never pack) and, for tests only,
`CODE_PACK=always` (pack at every chance, and convert back at random
points too). Every `.code` fixture already runs interpreted, compiled
and `--release`. It also runs in both pack modes, and every answer must
agree. A missed path shows up as a difference, not as a rare crash in an
app. `CODE_CHECK_LEAKS` runs too.

## Stages and size

| Stage | What | Estimate |
|---|---|---|
| A | `NUMBERS`: runtime readers and writers, append, literals, release, number reads and writes in line, M1, the two modes | runtime +500–700 lines, codegen +250 |
| B | `BOOLEANS` the same way (sieve) | +200 |

Each stage is measured on its own against the 10% gate, with Aquarium's
wasm size and frame time.

Expected, if the models hold: sieve ~2.5× faster at B, matrix toward C at
A (with step 2). Lists of records are unchanged.

## Risks

- **A runtime path that writes through a pointer into a list** without
  asking for slots. This is what the two modes are for, and why
  `code_index_ref` answers a scratch instead of converting.
- **Conversion moves the block.** A pointer into a list held across a call
  that may convert it would dangle. Conversions happen only in
  `list_slots_mut`, by owners of the list; the review lists every caller.
- **wasm size.** In-line paths are loop-only, as today.

## Decisions for the owner

1. M1 (no ABI change) or M2 (ABI 3, every module rebuilt).
2. Start with stage A (numbers) and measure before booleans.
