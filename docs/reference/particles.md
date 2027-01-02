# Particles, send and emit

## Particles

`ClassName { fields }` — any uppercase-first name — is **pure parser sugar**
for an object literal with a `"_class"` field prepended. No new value type,
no schema, no validation.

```code
log = Log { message = "hi" }
assert log._class = "Log"
assert log = { _class = "Log", message = "hi" }
```

**The brace is optional, and the rule is total: an uppercase-first name is a
particle wherever it is read.** With no fields it is the empty one of that
class, so a handler answering with one says it in a word:

```code
Check {} =>
    return Checked

assert Checked = Checked {}
ready = Ready
assert ready ∈ Ready
```

That works because an uppercase name can no longer be a **binding**. A
variable, a `get`, a field list's name and a loop's variable all need a
lowercase one — binding an uppercase name would make a name nothing could
ever read back, so it is refused at the binder rather than left as a silent
dead end.

Because it is only sugar, a particle is structurally equal to a hand-written
object with the same fields. There is no hidden tag.

## send

There is no print statement, no file I/O, and no core library of functions.
The way a program reaches the outside world is to `send` a particle to a
handler:

```code
link "arrays" as arrays
send Length { value = [1, 2, 3] } to arrays get n
assert n._class = "LengthResult"
assert n.value = 3
```

- **`to core`** dispatches to a handler compiled into the runtime itself.
  Core stays deliberately minimal: `Timestamp` (Unix seconds), `TimezoneOffset`
  (minutes to add to UTC for the clock where this is running — `Timestamp`
  cannot say what *day* it is for the person reading, and that is the only
  day a calendar column can be sorted by),
  [`Linked`](hosting.md#linked) (whether this run is a module somebody linked, rather
  than a program of its own), and [`Exit`](#exit). Every
  core result comes back as a *particle*, never a bare value.
- **Length** belongs to `arrays` and `strings` (Unicode characters).
  Install/link the appropriate module. Core has no other handlers than these
  four (an `Exception` for any other), and `code check` says so (`unknown-handler`) where one is written. Index-context `length`
  remains a language operation.
- **`to this`** dispatches to a [handler](handlers.md) of the file it is
  written in.
- **`to <name>`** dispatches to what is [linked](modules.md) by that name, a
  `.code` file or a native module.
- **`get <name>`** binds the result. Without it the result is discarded —
  `get` is optional, and a particle sent for its effect names nothing.

The code waits: the line under a `send` runs once whoever it was sent to is
done. It always says `to` whom, and that one alone gets it.

`get` also takes a **field list**, the same one a
[handler](handlers.md) declares — the two sides of a `send` ask the same
question of the same particle, so they ask it in the same words:

```code
link "arrays" as arrays
link "strings" as strings
send Length { value = [1, 2, 3] } to arrays get { value }
assert value = 3

send Length { value = "abcd" } to strings get { value as size }
assert size = 4
```

Taking a field apart this way is exactly `.field`: a field the answer does
not carry is null, and an answer that is not an object is an error. There is
no answer to ask about then, so a failure always goes up from such a `send`;
take the answer whole where whether it worked is the point (`if n ∈ Exception`
straight under it — see [Errors](errors.md)).

Dispatch is by the particle's runtime `_class`, not by the name written at
the call site — so a particle built elsewhere and passed in a variable
dispatches to the same handler.

A bare uppercase name is the empty particle of that class, here as anywhere
else: `send Timestamp to core` is exactly `send Timestamp {} to core`. See
[Particles](#particles).

Note `get` is not `as`: `get` names the *result of a `send`*, while `as` names
a *linked module* — or, inside a field list, renames one field.

## emit

`emit` says that something happened. The code does not wait for anybody, and
nothing comes back:

```code
sent = []

Order { item ∈ String } =>
    emit Ordered { item = item }
    sent += "order taken"
    return Done

Ordered { item ∈ String } =>
    sent += "mail about $item"
    return Done

send Order { item = "soup" } to this
assert sent = ["order taken"]    | the event is still on its way
```

- **It is heard when the whole job is done**: the handler that emitted it has
  returned, and so has whoever called that one. A job is one thing arriving at
  the top of the program: its top level, a request, a timer's tick, a click. A
  round of a loop at the top level is one too, so a program that never leaves
  such a loop hears its events all the same.
- **In the order emitted.** What a listener emits goes to the end of the line.
- **By everyone who handles its class**: each linked module that says it takes
  it, in `link` order, and then the program's own handlers, a linked file before
  the file that links it. Nobody at all is no mistake. A module linked inside a
  handler hears only what is sent `to` it, and `core` hears nothing by itself.
- **`emit … to <name>`** is for that one only, as is `to this`. One that does
  not take the class is an error, before the run where the class is written out.
- **`emit … to base`** is for [the files that link this
  one](modules.md#to-who-links-this-file), those of them that handle it.
- **It carries the values of its moment.** What the program does to them
  afterwards does not change it.
- **It has no `get`**, and what a listener returns is nobody's. One that fails
  does not keep the others from hearing: the failure goes to the program's
  `Exception … =>`, like [any other](errors.md) nobody asked about. An event
  goes out even when the handler that emitted it fails later.

Which of the two is a question of whether the next line needs it done. `send
Save { … } to store` when it does, `emit Saved { … }` to tell whoever cares.
Classes tend to follow: a command for the one, what happened for the other.

## Exit

A program ends by itself: after its last statement, once no module it linked
is still serving. `Exit` ends it before that, where it stands, and `code` is
the status whoever started it sees: a whole number from 0 to 255, where 0 is
the word for "it went well".

```code
Exception { message ∈ String, … } =>
    send Exit { code = 1 } to core
    return Done
```

Nothing after it runs, in the handler or anywhere else. What a module still
had to do is not waited for either, nor an event nobody has heard yet, so a file
is written and an answer sent before the `Exit`, not after.

Only a program that runs by itself can end. A module, an application a host
holds, a page and the prompt go on, and the `Exit` is answered with an
`Exception` that says so.

## Asking for a class

`expr ∈ Name` asks whether `expr` is a particle of the class `Name`: true when
it is an object whose `_class` is that name, false for anything else, never an
error. `∉` asks the opposite.

```code
Half { of ∈ Number } =>
    if of = 0, return Exception { message = "nothing to halve" }
    return Halved { value = of / 2 }

send Half { of = 8 } to this get h
assert h ∉ Exception
assert h ∈ Halved
```

It is the question `∈` always asks, whether a value is in a type. A class is
the type of its particles: `Exception` is short for
`{ _class ∈ "Exception", … }`, in a question and in a label alike.

A `type` the file declares under that name takes its place, and then the fields
are asked about too:

```code
type Point = { x ∈ Number, y ∈ Number }
p ∈ Any = Point { x = "a", y = 2 }
assert p ∉ Point                       | its x is a String
assert p ∈ { _class ∈ "Point", … }     | its class is Point
```

The six type names, `Any` and `Particle` **cannot name a class**: `x ∈ Number` always asks
for a Number.

Asked while the program runs, the question is never an error. A wrong class, a
missing `_class`, a non-object, the wrong type all simply answer false, the
same spirit as `=` being well-defined across mismatched types. One that the
compiler knows is never true is
[refused before the run](types.md#what-a-handler-answers). What stands on the right is a
name or a label, never a variable.
