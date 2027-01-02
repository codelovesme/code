---
name: code-language
description: Write, read and correct programs in Code (codelovesme), the small message-passing language in .code files. Use before writing any .code file, when a project has a .code/lock.json, or when a program run by `code` or `cdlvsm-code` fails.
---

# Code, for an agent

Everything needed to write correct programs in Code. It is not like the
languages you know: do not guess a form that is not here, it will be refused.
The full reference: https://code.codeloves.me/docs.html

## The shape of a program

```code
link "console" as term

type Shape = Circle ∪ Square
type Circle = { _class ∈ "Circle", r ∈ Number }
type Square = { _class ∈ "Square", side ∈ Number }

Area { shape ∈ Shape } =>
    if shape ∈ Circle, return Result { value = 3 * shape.r * shape.r }
    return Result { value = shape.side * shape.side }

total = 0
loop shape over [Circle { r = 1 }, Square { side = 2 }]
    send Area { shape = shape } to this get area
    total += area.value
assert total = 7
emit Print { value = "total: $total" } to term
```

- One statement a line. No `;`. Blocks are indented by four spaces, under a
  header with no colon and no braces. `{ }` is always an object.
- `|` starts a comment, to the end of the line.
- A comma separates two things **on one line**. Across lines the newline does
  it, and a comma before a newline is refused.
- A block of one statement may follow its header after a comma:
  `if x > 1, return R {}`. Exactly one.
- Lowercase first letter: a variable. Uppercase first: a class or a type.
- Names are declared above where they are used, handlers' state included.

## Values

Six types: Number (a double), String, Boolean, Null, Array, Object.

```code
n = 1.5
name = "Ada"
text = "Hi $name, \"quoted\", a dollar is \$, a new line is \n"
list = [1, 2, 3]
user = { name = "Ada", address = { city = "Paris" } }
assert user.address.city = "Paris"
assert user["name"] = "Ada"
assert list[9] = null
assert list[0] = 1
assert list[length - 1] = 3
assert list[1, length) = [2, 3]
assert "héllo"[1] = "é"
```

- Fields are written `name = value`, never `name: value`.
- `$name`, `$user.name`, `$list[0]` and `$list[i]` work inside a text. An
  expression does not: name it first. `"$value"` turns any value into text, an object into JSON.
- A long value goes on below inside round brackets, and nowhere else:
  `if (a = 1` / `and b = 2)`.
- A field may have any name, `mail.to` and `{ to = "ada" }` too. In a heading or
  a `get`, one that is a word of the language needs another: `{ to ∈ String as who }`.
- A missing key or index reads as null, and so does a field that may be left
  out. A field of null is an error, and so is reading at null: `list[null]`.
- `length` means this only inside `[ ]`. Elsewhere use `Length` of `arrays` or
  `strings`.
- An index is a whole number. `list[1.5]` is an error; round with `Floor` of
  `math`.

Changing a value:

```code
fishes = [{ x = 0 }, { x = 1 }]
saved = fishes
fishes[1].x = 10
fishes += { x = 2 }
assert fishes = [{ x = 0 }, { x = 10 }, { x = 2 }]
assert saved = [{ x = 0 }, { x = 1 }]
point = { x = 1 } + { y = 2 }
assert point = { x = 1, y = 2 }
```

- `x = …` makes a name or changes it. There is no `let`. Nothing may shadow a
  name in scope, so a `get`, a loop name or a field may not reuse one.
- A change touches that variable only. There are no references.
- `+` adds numbers, joins a text with a text, a Number or a Boolean (null is an
  error: write `"$name"`), puts a value at the end of a list, joins two lists, and joins two objects (the right
  one wins). Any other value goes into a text as `"$value"`.

## Operators

`or`, `and`, `not`; then `=` `≠` `<` `>` `≤` `≥`; then `∈` `∉`;
then `+` `-`; then `*` `/`; then unary `-`. All of them are one character: type
`!=`, `<=`, `>=`, `\in`, `\notin`, `\union` and run `code format`, which turns
them into `≠ ≤ ≥ ∈ ∉ ∪`.

- `=` compares any two values, by content. A single `=` also assigns; there is
  no `==`.
- `<` and the like take Numbers only. To order texts use `Compare` of `strings`.
- `and`, `or`, `not`, `if` and `assert` take Booleans only: `if list` is an
  error, write `if list ≠ []`.
- `x ∈ Number` asks for a type, `x ∈ Point` for a particle of that class, or
  for the file's own `type Point` if it has one.
- There is no `%`: `Mod` is in `math`.
- A question that is never true, and a field that is never there, are refused:
  the compiler knows what each handler and module answers. A field only some
  answers have may be null: `if r.z ≠ null, …` before using it.

## Conditions and loops

```code
found = null
loop name over ["ada", "alan"]
    if name = "ada", continue
    found = name
    break
assert found = "alan"

line = ""
loop key, value over { a = 1, b = 2 }
    line += "$key=$value "
assert line = "a=1 b=2 "

n = 100
loop
    if n < 10, break
    n = n / 2
```

No `else`, `while`, `for`, `switch` or ternary. Give a name its usual value and
change it in an `if`, or `return` early from a handler. To count, loop over
`Range` of `arrays`.

## Handlers, `send` and `emit`: instead of functions

```code
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

send Divide { a = 10, b = 4 } to this get q
assert q ∈ Quotient
assert q.value = 2.5

send Divide { a = 10, b = 4 } to this get { value as half }
assert half = 2.5

send Divide { a = 1, b = 0 } to this get r
assert r ∈ Exception
assert r.message = "division by zero"
```

- A handler is top level only, named by the class it takes, once in a file.
  `return` gives one particle: `Class { … }`, never a bare value. Every way
  through a handler ends in one, `return Done` if there is nothing to tell.
- `send` is a statement. It cannot be part of an expression: `get` the answer,
  then use it.
- Every field has a label: `Greet { who } =>` is refused. It must be given and be
  of that type. One that may be left out says `∈ String ∪ Null`, one that may be
  anything `∈ Any`.
- A field the list does not name is refused, unless the list ends with `…`:
  `Request { path ∈ String, … } =>`. Write the `…` where a module sends the particle: it
  carries more than one program reads.
- `Name { field ∈ String as other } =>` renames a field for the body.
- A body sees the names of its own file that are above it, and may change them.
  It never sees the caller's names.
- A class no handler has is refused before the program runs where it is written
  out, and otherwise the `send` answers an `Exception`.
- `emit Ordered { … }` tells instead of asking: the code goes on, and once the
  whole job is done every handler of `Ordered`, in any file or module, hears it.
  No `get`, no answer, and nobody listening is no mistake. `emit … to x` is for
  one listener. Use `send` when the next line needs it done.
- There is no way to hold a handler as a value: no callbacks. Send a particle
  that says what to do.
- Recursion works, 64 deep in one handler. For more, loop.

**Errors.** An error ends the handler it is in, and its `send` answers
`Exception { message ∈ String, source, at, handler, … }`. To take it, ask in the
lines straight under the `send`; any other line ends that group:

```code
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

Mean { sum ∈ Number, count ∈ Number } =>
    send Divide { a = sum, b = count } to this get r
    if r ∈ Exception, return NoMean { why = r.message }
    return Quotient { value = r.value }

Page { sum ∈ Number, count ∈ Number } =>
    send Divide { a = sum, b = count } to this get r
    return Shown { text = "mean $r.value" }
    Exception { message ∈ String, … } =>
        return Shown { text = "no mean: $message" }

send Page { sum = 1, count = 0 } to this get page
assert page.text = "no mean: division by zero"
```

- Without that question the failure goes up from the `send`, and the lines under
  it do not run. Asking later is refused.
- A handler may end with its own `Exception { message ∈ String, … } =>`: the last
  thing in it, for whatever went wrong in it. What it returns is the answer.
- After that it goes to whoever emitted, and at the top to the program's own
  top-level `Exception { message ∈ String, … } =>`. One nobody takes is lost, and
  nothing is printed: write that handler in every program that runs for others.
- To fail on purpose, `return Exception { message = "…" }`. The `message` must be
  there.
- `pass` does nothing, for a body with nothing to do.
- `code test` reports every failure nobody took. To see them in a plain run, set
  `CODE_TEST=1`.

## Types

A name keeps the type of its label, or of its first value. Giving it another
is refused before the program runs.

```code
type Color = "red" ∪ "green"
type Point = { x ∈ Number, y ∈ Number, note ∈ String ∪ Null }

color ∈ Color = "red"
port ∈ Number ∪ Null = null
port = 8080
names ∈ Array of String = []
ages ∈ Object of Number = {}
anything ∈ Any = 1
anything = "text"
shapes ∈ Array of Particle = []
p ∈ Point = { x = 1, y = 2 }
open ∈ { x ∈ Number, … } = { x = 1, more = true }
```

- A label that names fields names all of them, unless it ends with `…`.
- Inside a type a field may go without a label: `{ x, y ∈ Number }` is `x ∈ Any`.
- What the file does not know is held to the label as the program runs, and what
  does not fit is an error.
- What may be anything (an `Any` field, JSON, a database) is asked about before
  it is used, or the program is refused: `if v ∈ Number`, `assert v ∈ Number`,
  `n ∈ Number = v`, or `v as Number`, which is the value itself and fails when it
  is no Number. Ask once for the whole: `body as { name ∈ String, … }`.
- So is a value of several types where only some of them are taken.
- A name labelled `Number ∪ Null` is asked before it is used as a number:
  `if port = null, return …`.
- `∈` takes a type, never a list or a variable: `Contains` of `arrays` tells
  whether a list holds a value.

## Modules: everything outside the program

Printing, files, time, the network and the rest are modules. Install one in the
project, then link it by name:

```sh
cdlvsm code install strings
```

```code
link "strings" as strings

send Split { value = "a,b", separator = "," } to strings get parts
assert parts.value = ["a", "b"]
```

- What a module takes and answers: `code handlers`, after linking it, lists
  every handler with its fields. Read it rather than guess. A comment right
  above a handler of yours is listed with it: say there what it is for.
- Another file of yours: `link "shapes" as shapes` for `shapes.code`, and
  `send … to shapes`. Its variables are not reachable. `to this` is the file the
  `send` is in.
- Each file links what it sends to, and two files may link each other. All links
  of one module are of the same one, so a database set up in the main file is set
  up for every file. `link new "mongodb" as history` opens a second.
- A file tells whoever links it with `emit Saved { id = 1 } to base`, which
  brings nothing back.
- A module can also send. `timer` and `http_server` push particles, which your
  handlers answer; the program stays up by itself while they do. Never write a
  waiting loop.
- `code list` shows what there is. Among them: `console`, `arrays`, `strings`,
  `math`, `objects`, `json`, `time`, `timer`, `env`, `fs`, `http_client`,
  `http_server`, `process`, `regex`, `csv`, `crypto`, `uuid`; in a page `dom`,
  `canvas`, `storage`, `router`.

What a linked file uses can be replaced by who links it, as a test does with a
database:

```code orders.code
| orders.code
link "store" as store

Order { item ∈ String } =>
    send Save { value = item } to store get saved
    return Ordered { id = saved.id }
```

```code store.code
| store.code
Save { value ∈ String } => return Saved { id = 1 }
```

```code fake_store.code
| fake_store.code
Save { value ∈ String } => return Saved { id = 99 }
```

```code
link "fake_store" as fake
link "orders" as orders
    use fake for store           | what orders.code calls `store`

send Order { item = "soup" } to orders get { id }
assert id = 99
```

A server:

```code waits
link "http_server" as server

Request { method ∈ String, path ∈ String, … } =>
    if path = "/health", return Response { status = 200, body = "ok" }
    return Response { status = 404, body = "nothing at $path" }

send Config { port = 8080 } to server get _
send Listen {} to server get listening
```

## What you will be tempted to write

| Not Code | Code |
|---|---|
| `let x = 1;` | `x = 1` |
| `x == 1`, `x != 1` | `x = 1`, `x ≠ 1` |
| `f(1, 2)` | `send F { a = 1, b = 2 } to this get r` |
| `{ a: 1 }` | `{ a = 1 }` |
| `if (x) { … } else { … }` | an `if`, then a second `if` or an early `return` |
| `for (…)`, `while (…)` | `loop x over xs`, `loop` with `break` |
| `// note`, `# note` | `\| note` |
| `` `total ${a + b}` `` | `sum = a + b`, then `"total $sum"` |
| `try { … } catch` | `get r`, then `if r ∈ Exception, …` |
| `print(x)` | `send Print { value = x } to term` |
| `x in xs` | `send Contains { value = xs, item = x } to arrays get r` |
| `[1, 2,]` | `[1, 2]` |

## Correcting a program

The command is `cdlvsm code`, written `code` for short below.

1. `code format main.code` lays it out, and says where it does not parse.
2. `code check` prints JSON: every mistake it can prove, each with `code`,
   `message`, `location` and often a `suggestion`. `code run` refuses the same
   ones, one at a time, so read them all here first.
3. `code run` runs it. A message names the file, the line and the column.
4. `code trace main.code -o trace.json` writes every `send` and `emit` with its particle
   and its answer. Read it when the result is wrong and nothing failed.
5. `code replay trace.json main.code`, after a change, asks the same messages
   again and says which answer is another one now.
6. `code test` runs every file in `tests/`. A test is a program that asserts;
   one whose name starts with `fail_` has to fail.

`code check` exits with an error when it finds one. Do not use `--no-check` to
get past it: what it refuses would fail or lose data.
