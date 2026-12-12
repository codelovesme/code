# A particle is a calling convention, not an object

Design note, 2026-12-07, after the owner asked for the structural change
rather than patches. Measured on PR #107's compiler, release builds.

## Today

| | one |
|---|---|
| C, a call that is not inlined (loop included) | 2.7 ns |
| C, the same call inlined | 1.0 ns (the loop alone) |
| `emit Twice { v = i } to this get r`, one handler | 150 ns, 1,245 instructions |
| the same with 100 other handlers | 1.2 µs |

A C call is cheap because the target is fixed when it compiles, the
arguments and the answer travel in registers, nothing is allocated, and a
stack frame is one register moved. The stack is not what costs.

An emit is expensive because the particle is a real object every time:
allocated, its key names copied in, checked, matched against every
handler's name by `strcmp` in turn, each field searched for by name and
copied out; the answer is another object, `r.value` another search by name;
then all of it is released. About twelve runtime calls.

## The change

Inside one compiled program, a particle stops being an object unless it has
to be one:

1. **Class names are numbers.** Every class gets a hash at compile time.
   `_code_dispatch_this` switches on the particle's class hash, then
   confirms with one compare. No chain of string compares; dispatch no
   longer grows with the number of handlers.
2. **A handler is a function of its fields.** `Name { a, b } => …`
   compiles to `_code_direct_Name(out, a, b)`. `_code_handler_Name(out,
   particle)` stays as a thin wrapper for every dynamic caller (a particle
   in a variable, a module, an inbound event, `to base`).
3. **`emit Name { … } to this` calls it.** The class is written in place
   and the program has that handler, so the target is known. The fields
   are evaluated in the order written and passed as they are, with no
   particle built, checked, searched or released. Tracing and `Trace`
   flows record the particle, so with either on the emit stays as it is.
4. **Then (step 2) plain values in registers.** A field or an answer
   field that is always a number goes as a `double`. The answer comes back
   as its class and fields, not an object, and `r.value` is that register.
5. **Then (step 3) an object only when it leaves.** A particle stored in a
   variable or list, sent to a module or re-emitted is built at that
   point, from the values it would have held.

Small handlers then inline by themselves (LLVM, internal linkage): the
"macro" the owner suggested, with no macro in the language. In the end
`emit Floor { v = x } to this get w` and `w.value` should compile to the
same code as C's `floor(x)`.

Nothing changes in the language, the interpreter or the module ABI: a
module still receives and returns particles as objects, built at the
boundary.

## Steps, each measured and logged in `performance-attempts.md`

- [x] 1. Hashed dispatch, a direct entry per handler, direct calls for
      `emit Name { … } to this`. Done 2026-12-07: an emit 151 → 87 ns, and
      88 ns with 100 other handlers (was 1,189); Aquarium's wasm a frame
      ~3.2 → ~2.3 ms.
- [x] 2a. Answers kept as their fields. A handler whose every `return`
      writes the same class with the same keys writes those fields into
      slots its caller hands it, and answers 1. A `get r` read only as
      `r.field` (`kinds::Kinds::answers`) keeps the slots as `r`; anyone
      else gets the object built from them. Done 2026-12-07: an emit
      87 → 31 ns (1,245 → 204 instructions since the start); Aquarium's
      wasm a frame ~2.35 → ~2.05 ms; wasm +3%.
- [x] 2b. No runtime calls on the way through. A number goes into an
      argument or answer slot as two stores; copies, nulls and clears call
      the runtime only when a slot holds something on the heap; the
      handler owns the argument slots it is handed instead of copying
      them; a small handler that emits to no handler is inlined into its
      callers (native only: in a page it cost Aquarium's module 43%, and
      the exit's in-line checks another 3%, so a page keeps calls there).
      Done 2026-12-07: an emit 31 → 6.8 ns native (C's call that is not
      inlined is 2.7 ns); Aquarium's wasm a frame ~2.05 → ~1.95 ms, wasm
      892K → 919K.
- [ ] 3. Particles built only where they leave the program's own code.

Each step is measured against the emit micro-benchmark, the workloads,
document_1m and Aquarium's frame. Each is checked by every fixture in `run`,
`build` and `build -r`, plus a fixture for: missing and extra fields, a
failing field, re-entry past the limit, `return` of a non-particle, nested
emits, an emit in a loop's fast version, and tracing on.
