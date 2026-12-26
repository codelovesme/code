# Handlers

A handler is the only thing in the language that resembles a function, and
`emit` is the only way to reach one. Core provides three; a native module
provides its own; and a program can define its own with `=>`:

```code
Greet { who } =>
    return Greeting { text = "hi $who" }

emit Greet { who = "ada" } to this get r
assert r is Greeting
assert r.text = "hi ada"
```

**The field list is not optional decoration.** Without it a body's `who` would
be the one name in the language that appears from nowhere. Listing the fields
mirrors the literal that constructs the particle and gives every name a
declaration site.

**The field list is the type of what the handler takes**, and like any other
[type](types.md#data-types) it is closed unless it ends with `…`.
`Point { x ∈ Number, y ∈ Number } =>` takes a
`{ _class ∈ "Point", x ∈ Number, y ∈ Number }`:

- A field with a label has to be there and in its type. One that may be left
  out says so, `y ∈ Number ∪ Null`; null counts as left out.
- A field without a label says nothing: it may hold anything, and is null when
  the particle has none.
- A field the list does not name is refused, which is what catches a misspelt
  one. **`…` at the end lets it in**: `Point { x ∈ Number, … } =>` takes any
  Point with an `x`, and the body does not see the rest. It is for a particle
  that several handlers each read a part of, and for one that comes from
  outside and may have more in it tomorrow: a request, a key, a `Trace`.

Where the emit is written out in the source, this is checked before the run. A
particle that comes from data, a module or a host is asked where it comes in:
if it is not in the handler's type the body does not run, and the emit answers
an `Exception` that names the handler and the field.

```code
Point { x ∈ Number, y ∈ Number } =>
    return Sum { value = x + y }

sent ∈ Any = Point { x = 1 }
emit sent to this get r
assert r is Exception
assert r.message = "handler 'Point' takes 'y' ∈ Number, and the particle has none"

more ∈ Any = Point { x = 1, y = 2, z = 3 }
emit more to this get r2
assert r2.message = "handler 'Point' takes no field 'z'"
```

**`as` renames a field for the body.** The field's own name is the sender's:
it has to match what the particle carries. The name the body reads it under
is the reader's, and a body is entitled to a word that fits it:

```code
DoChangePassword { email, current as current_password, password as new_password } =>
    return Changed { ok = current_password ≠ new_password }

emit DoChangePassword { email = "ada@example.com", current = "a", password = "b" } to this get { ok }
assert ok
```

The sender still sends `current` and `password`. Renaming rather than
adding: only the new name is in scope, so `current` is undefined in that
body. The same field list, and the same `as`, is what `get { … }` uses on
the other side of an [emit](particles.md#emit).

The rest of the rules:

- **Top level only**, like `link` — dispatch is one program-wide table, and
  a linked source file's handlers join it: `to this` reaches a handler in any
  of a program's files, whichever of them links which. A second definition of
  the same class is an error.
- **`return` must yield a particle**, so every result has a class to ask
  about with `is`. A body that never returns yields null, which is fine: plenty of
  handlers exist for their effect rather than their answer.
- **No matching handler is null** while a program runs, not an error — the
  same answer `to core` and a native module give. Where the class is written
  out, `code check` says it first (`unknown-handler`): `to this`, `to core`,
  and `to` a module that comes with its contract. Emitting is not a demand: whether to act on a
  particle is the recipient's business, so a class nothing handles simply
  produces nothing. This reversed on 2026-08-28; see
  [`docs/todo/errors-as-particles.md`](../../docs/todo/errors-as-particles.md) for
  the model it is the first step of.
- **The body's enclosing scope is the top level**, never the caller's. It
  reads and reassigns top-level bindings and linked module aliases (it must:
  `link` is top-level too, so otherwise a handler could never print), but a
  caller's locals are invisible to it. It sees the names declared above the
  handler in its file and not the ones below, so state goes above the handlers
  that use it. Ordinary scope rules apply inside.
- **A handler's depth is bounded** — see below.

## Recursion, to a bound

A handler may emit to itself, or to one that emits back to it, so a tree is
walked as a tree:

```code
Count { node } =>
    total = 1
    loop child over node.children
        emit Count { node = child } to this get below
        total = total + below.value
    return Counted { value = total }

leaf = { children = [] }
emit Count { node = { children = [leaf, { children = [leaf] }] } } to this get n
assert n.value = 4
```

What it may not do is go on without end. Past **64 live invocations of one
handler** the emit answers an `Exception`, and the invocations already
running are untouched: each gets that answer back as a value and decides for
itself. The program never overflows its stack; 64 frames fit in a browser's
1 MiB too, and the number is the same in every backend. It used to be a rule
before the program ran as well (`handler cycle: A -> B -> A`), until
2026-10-24: a tree's depth is a fact about the data, not about the program.

## Watching an interaction: `Trace`

A program that defines `Trace` is handed one particle after each
**interaction**: everything that happened because of one thing arriving at the
top of the program. That is a top-level `emit`, or a particle a module pushed
(a request at a door, a timer's tick). A program that does not define it
records nothing. There is no flag and nothing to link. Where a trace goes is
the handler's own business:

```code
link "console.so" as console

Trace { root, started, ms, ok, steps, dropped } =>
    if ms > 250
        emit Print { value = "slow: $root.class took $ms ms" } to console
```

- One that reads only some of these ends its fields with `…`:
  `Trace { root, ms, … } =>`.
- `root` is `{ from, class, particle, program }`. `from` is `this` for a
  top-level statement, or the alias of the module that pushed the particle.
  `particle` is the root's particle, whole, so redact it before sending it
  anywhere. `program` is explained below.
- `started` is Unix milliseconds. `ms` is how long the whole interaction took.
  `ok` is false when the root answered an `Exception`.
- `steps` is every boundary crossed, in call order, starting with the root:
  `{ id, parent, target, class, at, ms, ok, program }`. `parent` is the `id` of the
  step it ran inside (null for the root), which makes the list a tree. `at` is
  milliseconds from `started`. `target` is `this`, `base` or `module:<alias>`.
  Emits to `core` are not steps.
- Names and timings only: a step records its class, never its particle or its
  answer.
- At most 500 steps are kept. The rest are counted in `dropped`.
- `Trace` itself is never traced, so writing a trace somewhere never makes
  another one. It runs after the root has answered, with nothing else
  running.

**A host sees inside what it holds.** When a program that defines `Trace`
links a `--target shared` library while running (`link path as app`), the
library records too, and the host's `Trace` gets it:

- A call into the library (`emit X to app`) is spliced into the host's own
  trace, under the step that made the call. The library's steps carry
  `program`: the path it was linked from. The host's own steps have
  `program = null`.
- Something the library did on its own, such as a timer of its own firing,
  is an interaction of its own. It reaches the host's `Trace` with
  `root.program` set to that path.
- The library needs no `Trace` of its own, and its source does not change.

Both output modes behave the same. A compiled executable without `Trace`
carries none of the recording; a shared library carries it switched off
until a host asks.

**Browser tracing.** Defining `Trace` also opts a wasm
program in. Page callbacks are roots (`from = "page"`); a host asking a guest
uses `"host"`.
The guest bridge shares a live tree with its shell: a furnished module's
host callback is a child of the guest emit that asked it. `program` is the
guest's app name, or null for the shell. A shell defining `Trace` receives
its guests' traces; a standalone traced program receives its own.

Each wasm program must define `Trace` to include its internal emits.
Untraced guests still contribute their incoming event boundary when hosted
by a traced shell, but their internals are absent. This differs from native
shared libraries: an untraced wasm carries no recording calls or tracing
imports. An unanswered browser module call adds `answered = false` to its
step; a null result remains null. Deferred callbacks start new interactions,
with no trace held open while waiting. Rebuild the wasm and its shell's
`host.mjs` together to get the new optional tracing imports. See
[`docs/todo/trace-handler.md`](../../docs/todo/trace-handler.md).
