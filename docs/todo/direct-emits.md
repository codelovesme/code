# Emits to the program's own handlers as direct calls

Design note, 2026-12-07, for the owner's review before any code. Measured
on PR #107's compiler, release builds.

## What an emit costs today

| | 1 M times | one |
|---|---|---|
| a loop turn, `t = t + i * 2` | 1.7 ms | ~2 ns |
| `emit Twice { v = i } to this get r`, one handler in the program | 150 ms | 150 ns, 1,245 instructions |
| the same with 100 other handlers whose names sort before `Twice` | 1,183 ms | 1.2 µs |

Every application is built out of emits. Aquarium's `Floor` is two of them
(its own handler, then `math`), and `SinCos`, `Sqrt`, `Floor` and the
`Keep*` handlers run many times a frame.

Where the 1,245 instructions go: build the particle object (keys copied in),
`code_check_emittable`, find the handler (`_code_dispatch_this` is a chain
of `code_is_particle(p, "Name")` string compares over every handler, in name
order), copy each field out by name (`code_field`, a string search), build
the answer object, `code_check_particle` on it, copy `r.value` out by name,
then release the particle and the answer.

## Change

**1. A direct entry for each handler.** `Name { a, b } => …` also compiles
to `_code_direct_Name(out, a, b)`, which takes the field values as pointers
in the handler's declared order and runs the same body. The existing
`_code_handler_Name(out, particle)` becomes a wrapper: it reads the fields
with `code_field`, as now, and calls the direct entry. Every other caller —
a particle in a variable, a module asking its base, an inbound event, the
interpreter — is unchanged.

**2. `emit Name { … } to this` calls it when the compiler can see where it
goes.** Conditions, all checked at compile time:

- the particle is written in place as `Name { … }` (not a variable);
- `Name` is a handler of this program, and `_code_dispatch_this` would pick
  that handler (the same table; `to base` keeps the chain for now);
- tracing and `Trace` flows are off for the build (they record the
  particle; with them on, the emit stays as it is).

The fields are evaluated in the order written, as now. A field the handler
does not declare is still evaluated (for its effects and failures), then
dropped. A declared field the literal leaves out is null, as `code_field`
answers. The depth guard, the wasm stack check, `return`'s particle check
and the release of the handler's slots stay in the body, so failures read
the same.

**3. The chain itself, for every other emit.** The chain compares strings
in name order. It becomes a switch on the class name's hash (computed at
compile time for each handler, once at run time for the particle), then one
`strcmp` to confirm. Same handler chosen, same null for a miss. This alone
removes the 8× slowdown from the number of handlers.

## Expected

The direct path skips building, checking, dispatching and releasing the
particle and the per-field searches: about two thirds of an emit's cost by
the profile, so 150 ns → ~50 ns, and no longer growing with the number of
handlers. The answer object (`return Num { value = … }` and `r.value`)
still costs; making that cheaper is a later step, measured separately.

## Checks

- Every existing fixture in `run`, `build` and `build -r`, plus a fixture
  that covers: missing and extra fields, a field that fails, a handler that
  re-enters itself past the limit, `return` of a non-particle, nested
  emits, an emit inside a loop's fast version, and a program with tracing
  on.
- Before and after, logged in `docs/performance-attempts.md`: the emit
  micro-benchmark above, the workloads, document_1m, and Aquarium's frame
  in Chrome (30 fish), plus the wasm size.
