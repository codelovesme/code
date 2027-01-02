# Values

## Comments

`|` to end of line. One character, because there is nothing to tell it apart
from — `|` is not an operator in this language.

```code
| this is a comment
x = 1 - 2
```

## The six types

Six types, exactly JSON's: **Number** (an f64), **String**, **Boolean**,
**Null**, **Array**, **Object**. Every value is one of them. A `type` names a
set of such values (see *Data types*) and adds no seventh, and nothing a label
says changes what a binding holds — it holds whatever it was last assigned.
Those six names are what `∈` tests at bottom, what a type mismatch reports,
and, with the language's other types (`Any`, `Particle`), the only names a
particle may not be given.

That correspondence is a commitment, not a coincidence: **the set is closed,
and it stays JSON's.** New capability is expressed *with* these six rather
than beside them — a particle is an Object carrying a `_class` field, a
linked native module's alias is an Object of its constants, a core handler's answer is
an Object. There is no seventh type coming, and the two containers stay two:
folding Array and Object into a single ordered map was considered and
rejected, because `+`, serialization and the native
layout all still have to ask which one they are holding.

```code
n = 2.5
s = "hi"
b = true
z = null
xs = [1, "two", [3]]
obj = { x = 1, nested = { y = 2 } }
```

An object field is written `name = value`. The name is bare when it looks
like an identifier, quoted when it does not, and **built while the program
runs** when the quotes contain an interpolation:

```code
header = "Content-Type"
request = {
  url = "https://example.com"
  "X-Count" = 3
  "$header" = "application/json"
}
assert request["Content-Type"] = "application/json"
```

Any word is a field's name, the language's own included. Nothing else can be
called by one of those ([Names](names.md#words-of-the-language)):

```code
mail = { to = "ada", over = 2 }
mail.to = "alan"
assert "to $mail.to" = "to alan"
```

A field that takes its value from a variable of the same name may be written
as the name alone:

```code
who = "ada"
times = 3
assert { who, times, loud = true } = { who = "ada", times = 3, loud = true }
```

One rule underneath the three spellings: a key is a *name*, and a name is
text. Values are any expression, so unlike strict JSON an object literal can
reference variables — and so can a key.

An object has **each field once**. A name written twice in one literal
(`{ a = 1, a = 2 }`) is refused before the program runs. A name built while
it runs can still meet another, and so can a JSON text's or a module's: the
later value then takes the earlier one's place, as `+` would put it —
`{ "$k" = 1, b = 2, "$k" = 3 }` with `k = "a"` is `{ a = 3, b = 2 }`.

The value model is still exactly JSON's, but the *syntax* is no longer JSON's:
`"$obj"` renders `{"name":"ada"}`, which is what a JSON reader wants and no
longer what this parser reads. That was the trade — an object literal reads
like the record it is rather than like a wire format quoted into source.

Objects keep **insertion order** for iteration and printing. Equality compares
by field name and value, regardless of field order (see [Equality](#equality)).
Literals may span lines:

```code
nums = [
  1
  2
]
```

In round brackets a line's end is nothing, so a long value goes on below:

```code
age = 30
member = true
if (age ≥ 18
    and member
    and age < 65)
    age = age + 1
assert age = 31
```

A number is written in decimal digits, `12` or `0.5`: no exponent, no hex, no
`_`, and a digit on each side of the point. Zero has no sign in a text:
`0 * -5` is 0, and reads `0`.

## Strings and interpolation

`$name` inside a double-quoted string splices that variable in. Escapes are
`\n`, `\t`, `\r`, `\"`, `\\`, `\$` for a literal dollar sign, and `\u{…}` for any
character by its code point, in one to six hex digits: `"\u{e9}"` is `"é"`, and
`"\u{200b}"` is a space of no width that a reader can see is there. Only
`\u{0}` is refused, since a text ends at its first zero.

A text may go over several lines, and each of them ends in one `\n`, also where
the file was saved on Windows. A file is UTF-8. It cannot hold a character that
changes the direction a line is shown in, not even in a comment, as the line
could then look like another program: in a text it is written `\u{202e}`.

```code
who = "ada"
n = 3
assert "hi $who, $n rounds" = "hi ada, 3 rounds"
assert "costs \$5" = "costs \$5"
```

A `$` that is not followed by an identifier is a lex error, not literal
text — so a stray dollar is reported rather than silently printed.

**Fields are read, as deep as they are written**: `"$box.lid.colour"` is the
colour. It reads exactly as `.` does outside a string: a field that is not
there is null (`"$box.lid"` on an empty box is `"null"`), and reading a field
of that null is an error (`"$box.lid.colour"` on an empty box stops, as
`box.lid.colour` would). Check the level above first when it may be absent.
Until 1.8.7 only the name was read and `.lid` was left as literal text, which
nobody ever meant and which said nothing about it.

A dot that does not begin a name is still text, so a sentence can end:
`"$total."` is `"3."`.

**An element is read by a number or by a variable's name**, right behind what it
is an element of, and the path goes on from there:

```code
people = [{ name = "ada" }, { name = "alan" }]
i = 1
assert "$people[0].name and $people[i].name" = "ada and alan"
```

What is read is a *path*, never a whole expression: there is no `"$a + b"`, and
`"$people[length - 1]"` is refused. Give it a name on a line above. A `[` that
begins neither a number nor a name is text; one that does, and is only text, is
written `\u{5b}`.

A **String** splices in bare; every other type renders as compact JSON, which
means a string *nested* inside an interpolated array or object keeps its
quotes, and its control characters are escaped, so the text is JSON a reader
takes back. Interpolation is total — no value is uninterpolable.

```code
s = "hi"
arr = [1, "a"]
whole = 3
assert "$s" = "hi"
assert "$arr" = "[1,\"a\"]"
assert "$whole" = "3"          | numbers: shortest form that round-trips, whole ones in full
```

## Equality

`=` and `≠` are defined for any two values and never fail; mismatched types
are simply unequal. Containers compare all the way down, and the two of them
do not follow the same rule:

- An **array** compares by position. Its order *is* its identity.
- An **object** compares **by field name**. Its order is not.

```code
assert { a = 1, b = 2 } = { b = 2, a = 1 }
assert [1, 2] ≠ [2, 1]
```

That split is JSON's: an array is a sequence, an object is a set of members
with no order of their own. The language still *keeps* the order a field was
written in — `loop` walks the fields in that order, and printing shows it —
but keeping an order and comparing by it are two different things, and only
the first was ever wanted here.

A module that rebuilds a result out of JSON hands the fields back in whatever
order its parser chose, and a correct `assert v = { a, b }` holds all the same.

## Reading members

`.field` and `[index]` read. Written on the left of `=` they set one part of
a variable's value instead — see [Setting a part](#setting-a-part).

```code
point = { x = 1 }
nums = [10, 20]
assert point.x = 1
assert nums[0] = 10
assert nums[1 - 1] = 10          | the index is an expression
```

Four different rules, deliberately:

- **Wrong operand type is an error.** `.` requires an Object; `[]` requires
  an Array, an Object or a String. `5[0]` and `"abc".length` both fail loudly
  rather than quietly answering null — loudly meaning it is a failure, an
  `Exception` that goes to whoever takes it (see [Errors](errors.md)).
- **An absent member is null.** `obj.nope`, `obj["nope"]`, `nums[99]`: all
  null. The operand type was right; the lookup just found nothing.
- **A value of another type is not an index.** An element is at a Number and a
  field is under a String, so `nums["0"]`, `"abc"[true]` and `obj[0]` are
  errors, as setting `nums["0"]` is: nothing could ever have been there. Null is
  one of them: `nums[null]` looks for nothing, because the position was never
  set.
- **A fraction is not an index.** `nums[1.5]` and `"abc"[1.5]` are errors, as
  setting `nums[1.5]` is. No element could ever have been there, and `/` gives
  a fraction whenever the numbers do not divide: `(low + high) / 2` needs
  `math`'s `Floor` before it is an index.

The second is load-bearing: a linked module's alias is an object with
nothing in it, so reading any name through it is a missing field, and answers
null.

An array is keyed by **Number**, an object by **String** — the same split
`loop` uses.

**`length`, inside an index, is the length of what is being indexed:**

```code
xs = [1, 2, 3]
assert xs[length - 1] = 3
```

It is not a reserved word — `RandomCode { length = 12 }` is a field name in
several module contracts — so it means this only here, and a *variable* of
that name is refused instead. It answers for a string (characters, not bytes)
and an object (its field count) as well as an array.

**With a second bound it is a range**, and the brackets say which ends are
included — the interval notation, so `[a, b]` takes both and `[a, b)` leaves
`b` out. The comma is the same one that separates two of anything else on one
line:

```code
xs = [1, 2, 3]
assert xs[0, length) = [1, 2, 3]      | up to but not including
assert xs[0, length - 1] = [1, 2, 3]  | the same, said closed
assert xs[0, length - 1) = [1, 2]     | everything but the last
assert xs(0, length) = [2, 3]         | everything but the first
```

A `(` can only mean this: there are no calls in the language, so nothing else
can follow an operand with one. One bound in round brackets is refused — a
single element is `xs[i]`.

Both bounds **clamp** rather than fail: a single index past the end already
answers null, so a range past the end answers the part that is there, and
`from` at or after `to` is empty. A fraction is an error here as it is in
`xs[i]`: `xs[0, length / 2)` needs `math`'s `Floor`.

**A string indexes and ranges too**, in characters rather than bytes — the
same rule `Length` counts by:

```code
s = "héllo"
assert s[1] = "é"
assert s[0, 2) = "hé"
assert s[1, length) = "éllo"
```

One character comes back as a one-character String; there is no character
type, and there are only six. Out of range is null, an empty range is `""`.

Between them these are pop, shift, take and drop, which is why none of those
is a core handler.

## Setting a part

The same `.field` and `[index]` on the left of `=` (or `+=`) set one part of
a variable's value, as deep as the path goes:

```code
fishes = [{ x = 0, y = 0 }, { x = 1, y = 1 }]
fishes[1].x = 10
fishes[1].y += 5
assert fishes[1] = { x = 10, y = 6 }
```

**It is still the variable that changes, never a value someone else holds.**
`fishes[1].x = 10` means `fishes` = the old value with that one part
replaced. Whatever else held the old list, or the old fish, keeps it:

```code
fishes = [{ x = 0, y = 0 }, { x = 1, y = 1 }]
taken = fishes[0]
school = fishes
fishes[0].x = 7
assert taken.x = 0
assert school[0].x = 0
```

That is the same rule as `xs += x`: a value held by this variable alone is
changed where it stands, and a value held anywhere else too is copied first —
one level at a time, so setting one fish in a list of a thousand copies at
most the list and that fish, and nothing when nothing else holds them. A
`loop ... over fishes` holds the list it walks, so writing `fishes[i]` inside
it changes `fishes` and leaves the walk on the list it started with.

The rules for each step:

- Every step but the last must find something: an array element that is
  there, or an object field that is there. `o.a.b = 1` with no `a` is an
  error rather than a quietly built `{ a = { b = 1 } }`.
- **An object's last step may name a new field**; it goes on the end, the
  place `+` would put it. `o["$name"] = v` sets a field named at run time.
- **An array's index must be a whole number below its length.** Unlike a
  read, a write past the end is an error: `xs += x` is how a list grows.
- A string, a number, a boolean or null has no parts to set.
- A type is given to the variable (`fish ∈ Fish = …`), not to one of its
  parts.
