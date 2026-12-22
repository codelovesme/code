# A join is built once

Design note, 2026-12-14. The owner's rule: a value is copied when it is
assigned, not on the way there. Today the compiled code copies at every
step of an expression.

## Today

`document_1m` changes one character of a 1 MiB text 64 times:

```
text = text[0, step) + "b" + text[step + 1, length)
```

That compiles to two slices and two adds, and each of them builds a new
block:

| step | copies |
|---|---|
| `text[0, step)` | `step` bytes |
| `+ "b"` | `step + 1` bytes |
| `text[step + 1, length)` | ~1 MiB |
| `+` the tail | ~1 MiB, again |

C copies the 1 MiB once. Code copies it twice, and 92% of document_1m's
time is that `memcpy` (performance log, 2026-12-07). Code is 101 ms, C is
41 ms.

The same holds for any `a + b + c`: each `+` copies everything to its left
again, so a chain of n texts copies the first one n − 1 times. A list chain
(`list[0, i) + [x] + list[i + 1, length)`) is the same, and it also raises
and lowers every element's count once per step.

## The change

Inside one expression a slice or an add result is used only by the next
`+`, so it does not need to be a value of its own yet. A chain of `+` keeps
a **pending join**: a short list of pieces, each one a borrowed range of a
text (pointer and byte count), or a text the join owns. The result is
built once, when the chain ends: one allocation, one copy of each byte.

- **Slices in a chain.** `code_slice_piece` does everything `code_slice`
  does (the same checks, the same errors, in the same place), except that
  for a text it records the range instead of copying it. Anything that is
  not a text comes back as a value, built just as `code_slice` builds it.
- **Each `+` in the chain.** `code_join_step` applies `code_add`'s rules in
  the same order. Text + text, and text + a number, boolean or null (which
  is rendered as `code_to_text` renders it), add a piece. Any other pair
  builds the pending text first and then calls `code_add`. So every kind
  error happens where it happens today, with the same words.
- **The chain's end.** `code_join_finish` sums the pieces' lengths,
  allocates once, and copies each piece into place.

The order of evaluation does not change. Leaves are evaluated left to
right as they are now, and each `+` runs right after its right side, as
now. Only when the bytes are copied moves.

### Why a borrowed piece stays valid

A piece points into a value that the expression has read: a variable, a
field, or a temporary. Nothing can change that value before the chain
ends:

- Code expressions have no side effects. There is no emit, no assignment
  and no handler call inside an expression (`ast.rs`, `Expr`).
- Temporaries are cleared at the statement's end, or after a literal's
  item has been copied in (`clear_temps_from`). Either way that is after
  the chain inside it has finished.
- `text = text[…] + …` writes `text` only after the join is built, as
  `code_add` already does ("`out` may be one of the operands").

So a borrowed piece never outlives the chain, and no value stored anywhere
is ever a view. The value layout does not change, and neither do modules,
wasm hosts or the trace.

### Lists, in a second step

The same, with pieces that are runs of 16-byte slots: each element is
retained once, at the finish, instead of once per step. The text step is
measured first. Lists come only if the text step pays.

### The interpreter

`code run` gives the same results today and keeps doing so. It can take
the same idea later, on its own measurement.

## What it will not do

- Skip a check. Every check runs where it runs today.
- Change the language, a result or an error message.
- Match benchmark patterns. It applies to every `+` chain that has a slice
  in it or has three or more parts.

## Checks

- A new fixture, `tests/join_once.code`, run interpreted and compiled:
  every pair of kinds in a chain (text, number, boolean, null, list,
  object), slices past either end, wide characters at the cuts, empty
  pieces, `s = s[…] + s`, a chain inside a list and an object literal, and
  each kind error on its own and after a slice.
- The whole suite with `CODE_CHECK_LEAKS`.
- Measured: document_1m, string_build, dictionary, the other workloads, and
  the Aquarium wasm size. Logged in `docs/performance-attempts.md`, kept or
  not.

## Expected

document_1m loses one of its two 1 MiB copies a step: from ~101 ms to
roughly 55–60 ms (C 41 ms). Chains of short texts (`"a" + b + "c"`) do one
allocation instead of n − 1. The cost is three small runtime functions and
one codegen path for `+` chains, an estimated ~150 lines.

## Status (2026-12-14)

The text step is built (PR on branch `join-once`). document_1m went from
79 to 60 ms on this machine, where C takes 46 ms: 1.7× → 1.3×. The other
workloads did not change, the Aquarium wasm grew 0.5%, and all 364 tests
pass. Lists are the next step, if the owner wants it.
