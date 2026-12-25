# Conditions, loops and assert

## if and blocks

```code
x = 7
if x < 10
    x = 10
assert x = 10
```

**A block is the indented run of lines under its header.** There are no
braces on it: `{ }` means an object, everywhere, and nothing else. The body
ends where the indentation goes back.

There is **no `else`**, and there never will be. The condition is read for
its condition, which must be a Bool. The body is a scope, following the
[bindings and scope](names.md) rule above.

A block may hold its one statement on the header's own line, after a comma:

```code
Grade { score } =>
    if score ≥ 90, return G { letter = "A" }
    if score ≥ 80, return G { letter = "B" }
    return G { letter = "F" }

emit Grade { score = 85 } to this get { letter }
assert letter = "B"
```

which is what makes a run of guards writable. With no `else`, that run *is*
the multi-way conditional here.

**Indentation is structure only outside brackets.** Once inside `{`, `[` or
`(`, the closer is what ends the construct, so a multi-line literal lays
itself out however it reads best and nothing it does opens or closes a
block:

```code
Store { key, value } =>
    return Stored { key = key, value = value }

email = "ada@example.com"
emit Store {
    key = "user_" + email
    value = [
        1
        2
    ]
} to this get stored
if stored is Stored
    assert stored.key = "user_ada@example.com"
```

Blank lines and comment-only lines never open or close a block either, so a
comment can sit wherever it reads best. Indent with spaces: a tab is not a
width, it is a request that every reader's editor agree about one.

**A newline separates; a comma is how you stay on one line.** That is the
whole rule, and it is the same in all four places a list of things appears:

```code
a = 1, b = 2                     | two statements
if a = 1, b = 3                  | a header and its body
pair = { a = 1, b = 2 }          | an object's fields
list = [1, 2, 3]                 | an array's elements
```

Write them across lines and the commas are not needed:

```code
apps = [
    {
        name = "cart-web"
        title = "Cart"
    }
    {
        name = "ping-web"
        title = "Ping"
    }
]
```

**A comma a newline already separated is refused.** The comma has exactly
one job, so one with a line break behind it is a second spelling of the
separator that is already there — the same ground `;` was removed on. There
is one way to write each of the two shapes, not two:

```code
short = { a = 1, b = 2 }        | one line: the comma separates

long = {                        | across lines: the newline does
    a = 1
    b = 2
}
assert short = long
```

```code fails
both = {
    a = 1,              | refused
    b = 2
}
```

A **trailing** comma is refused for a different reason: the comma joins two
things, so one with nothing after it is a line someone did not finish.

A block written on one line takes exactly **one** statement. A second one on
the same line, `if x, a = 1, b = 2`, would read as part of the block and is
refused, after `if`, `loop` and `=>` alike: indent both on the lines below, or
start a new line for the one that comes after the block.

There is no `;`, and typing one says so.

An **empty body** has no spelling, because a block is a run of statements and
an empty run is nothing at all. Write the nearest thing — a body that does
nothing — after the comma.

## loop

One iteration construct, in three shapes.

**Over a container** — an Array or an Object:

```code
last = null
loop item over [10, 20, 30]
    last = item
assert last = 30
```

With two names, the first is the **key** and the second the value. The law is
`X[k] = v` for either container, so an array yields a zero-based Number key
and an object yields its field name:

```code
seen = ""
loop i, color over ["red", "green"]    | i = 0, 1
    seen += "$i $color, "
loop name, score over { alice = 10 }   | name = "alice"
    seen += "$name $score"
assert seen = "0 red, 1 green, alice 10"
```

Names right-align against `(key, value)`, so **one** name always binds the
value, whichever container you are iterating.

**Unbounded** — a bare `loop` has no iterable and no bound; only `break`
leaves it. This is how you write what other languages spell `while`:

```code
i = 0
loop
    i = i + 1
    if i = 5, break
```

To count from one number to another, ask `arrays` for the list and loop over
that. There is no counter to keep, so there is none that `continue` can skip:

```code
link "arrays.so" as arrays

emit Range { until = 5 } to arrays get turns
loop i over turns.value              | 0, 1, 2, 3, 4
    if i = 2, continue
```

**Accumulating** — there is no form for it, and that is the point. A loop's
body assigns names that reach outward like any other body's, so what survives
a loop is an ordinary binding declared before it. No collect form, no
`yield`, and no accumulator clause:

```code
sum = 0
loop x over [1, 2, 3]
    sum = sum + x
assert sum = 6

doubled = []
loop x over [1, 2, 3]
    doubled += x * 2
assert doubled = [2, 4, 6]
```

`loop … get out = init` said this in the header until 2026-09-09 and meant
exactly the line above — same scope, same body assignment, same behaviour
nested. `get` now means one thing in the language: an [emit](particles.md#emit)'s
answer.

`break` exits the innermost loop, `continue` starts its next iteration. Both
reach out through any number of enclosing `if` bodies — they act on the
enclosing *loop*, not the enclosing block. Outside a loop, either is a parse
error.

## assert

`assert <expr>` continues if the expression is `true` and fails otherwise. A
non-Bool is an error, not a falsy value — a condition is a Bool here, and
nothing converts.

Failing does not necessarily end the program: inside a handler it ends that
handler, which returns an `Exception` (see [Errors](errors.md)). At the top
level, where there is no handler to end, it does end the program.

```code
assert 1 < 2
assert [1, 2] = [1, 2]
assert not false
```

Programs are otherwise silent — there is no print statement in the language
(see [emit](particles.md#emit)) — so `assert` is how a fixture states what it means. Every
file in [`tests/`](../../tests) is a real program that asserts its own expectations.

A failure points at the statement it came from, however the program was
started:

```text
error: assertion failed
 --> demo.code:3:1
  |
3 | assert a = b
  | ^
```

That is the innermost statement, whether it sits in an `if`, a `loop` or a
linked file. A failure inside a handler does not end the program; it is the
handler's answer, and says where it came from in [`at`](errors.md).
