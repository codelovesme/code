# Particles and emit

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
assert ready is Ready
```

That works because an uppercase name can no longer be a **binding**. A
variable, a `get`, a field list's name and a loop's variable all need a
lowercase one — binding an uppercase name would make a name nothing could
ever read back, so it is refused at the binder rather than left as a silent
dead end.

Because it is only sugar, a particle is structurally equal to a hand-written
object with the same fields. There is no hidden tag.

## emit

There is no print statement, no file I/O, and no core library of functions.
The way a program reaches the outside world is to `emit` a particle to a
handler:

```code
link "arrays.so" as arrays
emit Length { value = [1, 2, 3] } to arrays get n
assert n._class = "LengthResult"
assert n.value = 3
```

- **`to core`** dispatches to a handler compiled into the runtime itself.
  Core stays deliberately minimal: `Timestamp` (Unix seconds), `TimezoneOffset`
  (minutes to add to UTC for the clock where this is running — `Timestamp`
  cannot say what *day* it is for the person reading, and that is the only
  day a calendar column can be sorted by), and
  [`Linked`](hosting.md#linked) (whether this run is a module somebody linked, rather
  than a program of its own). Every
  core result comes back as a *particle*, never a bare value.
- **Length** belongs to `arrays` and `strings` (Unicode characters).
  Install/link the appropriate module. Core has no other handlers than these
  three, and `code check` says so (`unknown-handler`) where one is written. Index-context `length`
  remains a language operation.
- **`to this`** dispatches to a handler the program
  [defines itself](handlers.md).
- **`to <alias>`** dispatches to a [linked module](modules.md).
- **`get <name>`** binds the result. Without it the result is discarded —
  `get` is optional, and an emit sent for its effect names nothing. A failure
  left there is [said](errors.md) on stderr; `get _` says that not even that
  is wanted, and binds nothing, so it may be written on any number of lines.

`get` also takes a **field list**, the same one a
[handler](handlers.md) declares — the two sides of an emit ask the same
question of the same particle, so they ask it in the same words:

```code
link "arrays.so" as arrays
link "strings.so" as strings
emit Length { value = [1, 2, 3] } to arrays get { value }
assert value = 3

emit Length { value = "abcd" } to strings get { value as size }
assert size = 4
```

Taking a field apart this way is exactly `.field`: a field the answer does
not carry is null, and an answer that is not an object is an error. It
follows that a failed emit destructures into nulls rather than announcing
itself — an `Exception` is an object with none of the fields you asked for.
Take the answer whole when whether it worked is the point (`assert n`, or
`n is Exception` — see [Errors](errors.md)).

Dispatch is by the particle's runtime `_class`, not by the name written at
the call site — so a particle built elsewhere and passed in a variable
dispatches to the same handler.

A bare uppercase name is the empty particle of that class, here as anywhere
else: `emit Timestamp to core` is exactly `emit Timestamp {} to core`. See
[Particles](#particles).

Note `get` is not `as`: `get` names the *result of an emit*, while `as` names
a *linked module* — or, inside a field list, renames one field.

## Asking with is

`expr is Name` asks which class a particle has: true when `expr` is an object
whose `_class` is that name, false for anything else, never an error. **`is
not` asks the opposite.**

```code
emit Timestamp to core get t
assert t is TimestampResult
assert t is not Exception
assert 5 is not Exception
```

A particle has no type of its own: `Point { x = 1 }` builds an ordinary object
whose `_class` field holds `"Point"`, and `is` asks about that one field. So **a
type and a class may share a name** and never meet:

```code
type Point = { x ∈ Number, y ∈ Number }
p = Point { x = "a", y = 2 }
assert p is Point
assert p ∉ Point        | its x is a String
```

The six type names are the exception: **they cannot name a particle**, and `x is
Number` is refused with the other spelling, `x ∈ Number`.

Until v3, `∈` asked both questions. `code check --write-is` rewrites a program
from before: `r ∈ Exception` becomes `r is Exception`, and a class in a label
becomes the type it is, `{ _class ∈ "Greeting", … }`.

Neither question is ever an error. A wrong class, a missing `_class`, a
non-object, the wrong type all simply answer false, the same spirit as `=`
being well-defined across mismatched types. What stands on the right is a
name or a label, never a variable.
