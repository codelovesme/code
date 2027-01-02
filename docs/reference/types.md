# Types

## Asking with ∈

`expr ∈ Type` asks whether a value is in a type: a set of values. **`∉` asks
the opposite**, and is exactly `not (expr ∈ Type)`: the parser builds that
tree, so there is no second rule to keep in step.

**One of the six** every value is, also available in the labels checked by
`code check`:

```code
assert 3 ∈ Number
assert "hi" ∈ String
assert true ∈ Boolean
assert null ∈ Null
assert [1] ∈ Array
assert { a = 1 } ∈ Object
```

**Any other type**: `Any`, `Particle`, a `type` the program declares, or a
label written right there (see *Data types* below):

```code
type Color = "red" ∪ "green" ∪ "blue"
assert "red" ∈ Color
assert "green" ∈ "red" ∪ "green"
assert [1, 2] ∈ Array of Number
```

A name the file declares no type for is a class, and the question is whether
the value is [a particle of it](particles.md#asking-for-a-class). One a letter
away from a type is refused before the program runs, and so is one that only
another file declares.

## Labels

`∈` also says what a variable or a handler's field holds. A variable has a label
where you give it one; [a handler's field always has one](handlers.md). A label is a type, and what
it is written on only ever holds a value in that type. It changes no value to
fit:

```code
port ∈ Number = 8080
Greet { who ∈ String } =>
    return Greeting { text = "hi $who" }
```

A label says what is inside, to the last field. Inside a label a field may go
without one of its own: `{ x, y ∈ Number }` is `{ x ∈ Any, y ∈ Number }`. An object is labelled by its
fields, each labelled in turn; a list by what every element is; a map — an
object whose names are not known in advance — by what every value is:

```code
Draw {
    shapes ∈ Array of { op ∈ String, x ∈ Number, y ∈ Number }
    grid ∈ Array of Array of Number
    counts ∈ Object of Number
    reading ∈ Any
} =>
    return Drawn { count = 1 }
```

**A field a label names has to be there**, and null is not there: one that may
be left out says so, `note ∈ String ∪ Null`. `Any` fits everything, null
included: a value that is any type on purpose, like a sensor reading. `of`
means this only after `Array` or `Object` in a label; it is an ordinary name
everywhere else.

**A value that may be null goes where null may**, and nowhere else until it is
asked about. Which of the two a place is, its own label says:

```code fails
Double { n ∈ Number } =>
    return Answer { value = n * 2 }

Keep { n ∈ Number ∪ Null } =>
    return Answer { value = n }

Use { n ∈ Number ∪ Null } =>
    send Keep { n = n } to this get kept        | fine: Keep takes null too
    send Double { n = n } to this get refused   | 'Double.n' expects Number
    if n = null, return kept
    send Double { n = n } to this get doubled   | fine: n is a Number from here
    return doubled
```

The refusal comes before the program runs. An operator is such a place as well
(`n + 1`), and so are an `if`, a `loop … over`, a variable, an element of a
list and a part of an object that is handed on whole. `if n ≠ null` answers for
what is under it, `if n = null, return …` for all that follows, and
`if n = null, n = 0` puts a value there.

Where null would be a mistake and not a case, say that it is not there:

```code
type Person = { name ∈ String, address ∈ String ∪ Null }

Label { person ∈ Person } =>
    assert person.address ≠ null
    address ∈ String = person.address       | a String from here on
    return Answer { value = person.name + ", " + address }

send Label { person = { name = "Ada", address = "Delft" } } to this get label
assert label.value = "Ada, Delft"
send Label { person = { name = "Alan", address = null } } to this get refused
assert refused ∈ Exception
```

An `assert` that does not hold ends the handler with an `Exception`, like any
other failure. It answers for the rest of the body, until the name is given
another value that may be null.

## Asking before use

The same holds for every type: **a value may be used where its type fits**, and
nowhere else until the program has asked. What a handler takes as `Any`, what
JSON or a database gives, what another program answers through a module, a field
nobody described: each may be anything, so an operator, a field read, an `if` or
a typed place refuses it before the program runs. So does a value of one of
several types, where only some are taken:

```code fails
Twice { of ∈ Any } =>
    return Sum { value = of * 2 }    | 'of' may be anything here, and '*' takes Number
```

There are four ways to ask, and all of them are ordinary Code:

```code
Total { of ∈ Any, tip ∈ Number ∪ String } =>
    if tip ∈ String, return Sum { value = 0 }      | tip is a Number from here on
    assert of ∈ { price ∈ Number, … }              | and of has a price
    return Sum { value = of.price + tip }

Lines { body ∈ Object } =>
    count ∈ Number = body.count                    | a label asks where it stands
    names = body.names as Array of String          | and so does `as`
    return Read { count = count, first = names[0] }

send Total { of = { price = 4 }, tip = 1 } to this get { value }
assert value = 5
send Lines { body = { count = 2, names = ["a", "b"] } } to this get read
assert read = Read { count = 2, first = "a" }
```

- **`value as Type` is the value**, which has to be of that type. Nothing is
  turned into anything: `"4" as Number` is refused, and what is only known as
  the program runs is an `Exception` there. It takes the one value before it, as
  `.field` does: `r.width as Number * 2` is twice the width.
- **Ask once, for the whole.** After `body as { count ∈ Number, names ∈ Array of
  String }` every part has its type, and nothing under it is asked again. A
  question about a part, `assert job.eta ∈ Number`, holds where the whole is
  handed on too: `Save { job = job + { state = "done" } }`.
- **No use, no question.** A value may be handed on, held, put in a list, an
  object or a text, compared with `=` and asked with `∈` whatever it is.
- **A name keeps the type it starts with**, so `n = 0` and then `n = r.count`
  asks as well: `n = r.count as Number`, or `n ∈ Any = 0` where it starts.
- An element read, `xs[i]`, has the type of the list's elements. It is null past
  the end, which nobody has to ask about and anybody may.

## Data types

One rule says what a name may be given, and every case is that rule applied:

1. **Every value has a type.** `12` is a Number, `"a"` a String, `[1, 2]` an
   Array, `{ x = 1 }` an Object. `Circle { r = 1 }` is a
   `{ _class ∈ "Circle", … }`: the short form states that type, and it is the
   only way a value gets a type beyond the six.
2. **A name takes its type from the label written on it, or else from the first
   value it is given.** A name is a variable, a field of a handler, a field of
   an object, an element of a list.
3. **Everything given to it afterwards must be in that type.** If not, the
   program is refused before it runs.
4. **A name that will hold more says so where it starts**, with a label: a
   union, `Any`, `Particle`, `Array of Particle`.
5. **A label is never switched off.** It is checked at every assignment, not
   only on its own line, before the run where the value is known and as the
   program runs where it is not.

There are no exceptions. `_class` is a field like any other, and null decides
nothing: a name that starts as null takes its type from the first real value.

| Written | Result | By |
|---|---|---|
| `x = 12` then `x = "text"` | refused | 2, 3 |
| `x ∈ Number ∪ String = 12` then `x = "text"` | accepted | 4 |
| `x ∈ Number ∪ String = 12` then `x = true` | refused | 5 |
| `c ∈ Color = "red"` then `c = "purple"` (`Color` is `"red" ∪ "green"`) | refused | 5 |
| `p ∈ Point = { x = 1, y = 2 }` then `p = { name = "ada" }` | refused | 5 |
| `o = { x = 1, y = 2 }` then `o = { name = "ada" }` | accepted: the type is Object | 1, 2 |
| `o = { x = 1 }` then `o.x = "one"` | refused: the field `x` started as a Number | 2, 3 |
| `s = Circle { r = 1 }` then `s = Square { side = 2 }` | refused | 1, 2, 3 |
| `s ∈ Particle = Circle { r = 1 }` then `s = Square { side = 2 }` | accepted | 4 |
| `a = Circle { r = 1 }` then `a._class = "Other"` | refused: the field's type is `"Circle"` | 1, 3 |
| `h = { _class = "Circle" }` then `h._class = "Other"` | accepted: written by hand, the field is a String | 1 |
| `xs = [1, 2]` then `xs += "three"` | refused | 2, 3 |
| `Point { x ∈ Number, y ∈ Number } =>` given `Point { x = 1 }` | refused: `y` is labelled and missing | 2, 3 |
| the same handler given `Point { x = 1, y = 2, z = 3 }` | refused: `z` is not in its fields | 2, 3 |
| `Point { x ∈ Number, y ∈ Number, … } =>` given the same | accepted: `…` opens it | 4 |
| `Point { x ∈ Any, y ∈ Number ∪ Null } =>` given `Point {}` | accepted: `Any` takes null, and so does `Number ∪ Null` | 2, 4 |
| `Point { x, y ∈ Number } =>` | refused: `x` does not say what it is | 3 |

What is not a name and can give several types has all of them from the start:
a list written with several types in it — `["Hi ", { tag = "b" }]`, the shape
of a page's children — or a handler that answers `Allowed` on one path and
`Refused` on another. An empty list (`[]`) takes the type of what first joins
it.

`code check` works these types out over the whole program, following values
wherever they flow (`b = a`, a list, a particle sent to a handler and what the
handler answers). `code run` and `code build` refuse what it refuses. What it
knows is also what lets compiled code keep a field at a fixed place.

A type is a set of values, and a label names one. Beyond the six types and
`Any`:

```code
type Color = "red" ∪ "green" ∪ "blue"
type Element = { tag ∈ String, children ∈ Array of (String ∪ Element) }
type PointParticle = { _class ∈ "Point", x ∈ Number, y ∈ Number }
type Size = 1 ∪ 2 ∪ 3
```

- **`type Name = <label>`** gives a label a name, for labels and `∈` alike.
  It belongs to the file it is written in: a file that links another does not
  see its types, and two files may use one name for two things. In one file a
  name is defined once. `type` is a word only at the start of a
  line, followed by a capitalised name and `=` — everywhere else it is the
  ordinary name it has always been (`attrs = { type = "button" }`).
- **`∪`** is one of several: `String ∪ Element`. `Array of` takes one part,
  so a union inside one is bracketed: `Array of (String ∪ Element)`.
- **A written value** is the set of just that value: `"red"`, `3`, `true`.
  `"red" ∪ "green" ∪ "blue"` is a subset of String, with no "enum" to learn.
- **A type may contain itself** inside a list or an object — an element's
  children are elements. One that is only itself (`type A = A ∪ String`) is
  refused before the program runs: no value could be checked against it.
- **An object label names every field there is**, and every one of them has to
  be there, unless its own label admits null (`note ∈ String ∪ Null`). Giving,
  reading or writing a field it does not name is refused, which is what catches
  a misspelt one: with `p ∈ Point`, both `p.z` and `p.z = 3`. **`…` opens
  one** — `{ a ∈ Number, … }` is any object with an `a` that is a Number, and
  what else it has may be read and written: a field that is not there reads as
  null.
- **A particle is an object with a `_class`**, so the particles are a type:
  `Particle`, predefined as `{ _class ∈ String, … }`. One class of them is a
  type like any other, `_class ∈ "Point"` being the set of one name, and the
  class's name alone is short for it: a variable that holds a `Greeting` is
  labelled `Greeting`, which is `{ _class ∈ "Greeting", … }`, unless the file
  has a `type` of that name. Any particle may be asked its
  `_class`, whether its label names it or not.
- **It is never a variable.** `3 ∈ xs` is refused: whether a list holds a value
  is `arrays`' `Contains`.

Building a particle is not checked against a type: `Point { x = 1 }` is the
object it spells, and the label of the handler it is sent to checks it where
it is used. At run time `∈ Type` asks the same question as `code check`, with
the same answer.

**Sending is giving.** A particle sent to a handler is given to the type its
fields spell, by the same rule as a value given to a name with that label:
what one refuses, the other does. The first mistake found is told of, a
labelled field that is missing or wrong before one too many.

**A label takes the place of the first value.** What it says holds at every
assignment, `+=` and part write (`p.x = …`), and on an object's field, a
`get`'s and an answer's.

## What a handler answers

What a `send` answers has a type too, and nobody writes it. For a handler in the
program it is read off its `return`s, and for a module's off its manifest:

```code
Find { at ∈ Number } =>
    if at = 1, return Spot { x = 1, y = 2 }
    if at = 2, return Spot { x = 1, y = 2, z = 3 }
    return Nowhere { at = at }

send Find { at = 1 } to this get r
if r ∈ Spot
    sum = r.x + r.y                     | every Spot has these
    if r.z ≠ null, sum = sum + r.z      | only some have a z
if r ∈ Nowhere, sum = 0
```

- **One type for each class it may answer.** Answers of one class with
  different fields are one type together: a field that some of them lack is
  `∪ Null`, one that holds different things is the `∪` of them. `Spot` here is
  `{ _class ∈ "Spot", x ∈ Number, y ∈ Number, z ∈ Number ∪ Null }`.
- **A question leaves of it what it asked for**: under `if r ∈ Spot` a `Spot`,
  and after `if r ∈ Nowhere, return` whatever else there was. Before any, a
  field that one of the classes lacks may be null.
- **It is followed** into the variables, lists and answers it is put in, so a
  field that changed in one handler is told of where another reads it.

Every use is held to that type before the program runs. What the compiler does
not know, a value from JSON or from a handler's field that is `Any`, is
[asked about](#asking-before-use) first.

**What can never be is a mistake**, and refused: a question that is never true
(`r ∈ Spto`, or `n ∈ String` where `n` is a Number), and a field that is never
there (`r.w`), in a text (`"$r.w"`) as anywhere. Whatever is written under such
a question never runs. To ask a value that is written out what it is not, as a
test of the language may, label it `Any`:

```code
odd ∈ Any = 5
assert odd ∉ String
```

Asking whether an element is there is never such a mistake: `xs[9]` and
`table[key]` are null where there is none.

## What is checked, and when

`code check` validates annotations when the value is statically knowable. It
also checks statically known local `send`s against the handler's field list: a
field of another type, at the field in the `send`, and a labelled one that is
left out. Both say where the label is (`declared_at`), which may be in another
file. The value need not be written there: one that this file builds is
followed to where a label asks more of it than it has.

```code fails
Point { x ∈ Number, y ∈ Number } =>
    return Ok

Make {} =>
    return Point { x = 1 }    | fine: a label is about what a handler takes

send Make {} to this get p
send p to this                | 'Point' takes 'y', and 'p' does not give it
```

A field that only some answers of the handler have
[may be null](#what-a-handler-answers), and is asked about first. A value that
is not known until the run is held to the label where it is given: at
the assignment, the part write, the `get`, and where a particle enters the
[handler](handlers.md). What does not fit is an error in the same words, and the
name keeps the value it had:

```code
Open { chosen ∈ Any } =>
    port ∈ Number = chosen     | the run asks
    return Opened { port = port }

send Open { chosen = "8080" } to this get r
assert r ∈ Exception
assert r.message = "'port' expects Number, and the string it is given is not one"
```

What is proven is not asked again, so a label on a value the program works out
itself costs nothing at run time.

`code check --write-types` writes labels into a program, from what the whole of
it shows: what is sent to each handler, in any of its files, and what its body
does with it. A label says no more than the program makes sure of: what comes
from outside and is a number only at times stays `Any`, to be asked about where
it is one. Every handler field that has no label gets one, and so does each `Any`, `Array` and `Object` in the labels there
are. An object longer than a line gets a `type`. It adds `∪ Null` to every label
some value leaves out, and ends a handler's fields with `…` where it is
sent more than they name. What comes out of a module and may be anything is
listed, with what the program uses it as. With `CODE_OBSERVE=<file>` set, a run writes down
what arrives, and `--observed <file>` adds that. Labels from before v3, when
null fitted every one of them, are brought up to date this way.

What is sent to a linked module is checked the same way, against the module's own
**contract**: the handlers it has, the fields each takes and their types, and
the class and fields of the answer.

```code fails
link "console" as term
link "strings" as strings
s = " ada "
emit Pritn { value = "hello" } to term        | no handler 'Pritn' (try 'Print')
send Contains { value = s } to strings get r  | 'search' is missing
send Trim { value = 5 } to strings get r      | 'value' expects String
send Trim { value = s } to strings get { v }  | the answer has no 'v' (try 'value')
```

A particle that is passed on as it came (`send r.value to term`) is held to the
same contract when it is sent: a field too many, missing or of another type is
the answer, an `Exception`, and the module does not get it.

The contract comes with the module and is kept in `.code/lock.json`, so it is
the one of the version installed. Every module published here has one. A
module without one is refused where it is linked (`no-contract`); how to write
one, or have `code build` write it, is in
[Writing a native module](writing-modules.md#capability-metadata).

What the module answers is held to the contract too, as it runs. An answer
that is not what the contract says does not reach the program: the sender
gets an `Exception` that names the module, the handler and what is wrong. So
what `code check` follows out of a module is what comes out of it.

It also reports everything `code run` and `code build` refuse before the first
statement, whether they check or not, each at the name it is about. They stop
at the first; `code check` lists them all:

| `code` | Refused |
|---|---|
| `undefined-variable` | a name nothing visible here has been given |
| `shadowed-name` | a `get`, a loop or a handler's field taking a name already in scope, or a value and a `link` of one name |
| `unknown-target` | `send … to name` where nothing is linked as `name` |
| `duplicate-link` | a second `link … as name` in one file |
| `duplicate-handler` | a second handler for one class in a file |
| `handled-elsewhere` | a `send … to this` of a class that another file handles and this one does not |
| `unlabelled-field` | a handler's field that does not say what it is |
| `type-definition` | a `type` defined twice, or that is itself with nothing around it |
| `type-change` | a name given a value of another type than it started with |

An operation that cannot succeed is an `impossible-operation`, in the words
the run would have for it: `name * 2` where `name` is only ever a text,
`n.field` of a number, `if n`, `loop … over 5`. Only what is proven is told of:
a variable the check has seen every value of, or a labelled field. Nothing is
said of null here. A question that is never true is `never-true`, and a
field that is never there is `absent-field`: `user.nmae`, where every value
`user` can be is known and none has it.

What is given to a label has one code for each mistake, wherever it is found:
`missing-field`, `unknown-field` for one too many, and `type-mismatch`. A value
whose own label says it may be null, or a field that only some of a handler's
answers have, in a place that does not take null and
with nothing before it that asked, is an `unasked-null`. Null read past the end
of a list is nobody's promise and is not told of. A value that may be anything
is an `unasked-any` in such a place, and one of several types of which the place
takes only some an `unasked-type`. Each is told once, where it is used first.

And it warns of what is allowed and is most likely a slip. Nothing is refused
for a warning:

| `code` | Pointed out |
|---|---|
| `unread-change` | `fish.x = 99` in `loop fish over fishes`, or on a handler's field, when nothing reads `fish` after it: it is a copy that changes, and `fishes[i].x = 99` is what was meant |
| `answered-question` | `if n ∈ Number` on a handler's field that is labelled `Number`: always so |
| `unknown-class` | `r ∈ Quotiant`, where it is not known what `r` can be, nothing is one and something is a `Quotient`. A class that is near no other is left alone, since it may come from anywhere |
| `linked-twice` | `link "jwt" as issuer` and `link "jwt" as verifier` in one file: two names for [one module](modules.md#one-module-or-one-of-your-own). `link new` makes the second one of its own |

A file that cannot be read as Code at all, or a `link` that leads nowhere, is
one `load-error`, with its place like any other.

A label therefore says what the handler is ready for, not what one example
held. What comes from outside (a request, a stored record, a device) is held
to it as well, to the last field: label such a value `Object`, or end its
fields with `…` and give those that may be left out `∪ Null`. A handler that
looks for itself (`if name ∉ String, return Refused { … }`) labels the field
`Any`. `code check` warns of a question that a label has already answered
(`token ∈ String` and then `if token = null`), since what is under it never
runs.

**`code run` and `code build` make that same check first**, and refuse a
program with an error that can be proven before it runs:

```text
error: field 'port' expects Number, but the statically known value is String — if it may be that too, label it `Number ∪ String` [type-mismatch]
 --> main.code:1:1
  |
1 | port ∈ Number = "8080"
  | ^
```

A label the program then contradicts, or a particle sent to a handler that is
not there, is a mistake nobody means, and this is the moment it costs least.
Only what is proven is refused. A particle whose class is not known before the
run is looked at as it is sent, and one that reaches no handler answers an
`Exception`.

`--no-check` skips the check, for a program that cannot be put right today. A
program `code run` has already built is not checked again, so a second run
starts as fast as it did.
