# Operators

| Tier | Operators | Notes |
|---|---|---|
| `or` | `or` | short-circuits |
| `and` | `and` | short-circuits, binds tighter than `or` |
| `not` | `not` | prefix |
| comparison | `=` `≠` `<` `>` `≤` `≥` | **non-associative** |
| `∈` | `∈` `∉` | a [type](types.md#asking-with-) or a [class](particles.md#asking-for-a-class) |
| additive | `+` `-` | |
| multiplicative | `*` `/` | |
| unary | `-` | negation |
| `as` | `value as Type` | [asks for a type](types.md#asking-before-use), and is the value |
| postfix | `.field` `[index]` | |

Every comparison operator is exactly **one character**: `≠`, `≤` and `≥` are
the real spellings, and `==`, `!=`, `<=`, `>=` are rejected with a message
saying so. [Typing them](#typing-the-symbols) takes no special keyboard. The only two-character operator in the language is `+=`.

`=` is both the equality operator and the separator in `x = …`.
They cannot collide: a statement's `NAME =` prefix is consumed before
expression parsing starts, so every `=` the expression grammar sees is an
equality.

Comparison matches at most one operator, so `1 < 2 < 3` is a parse error
rather than quietly grouping as `(1 < 2) < 3`.

A long one is put in round brackets, where it may go on
[below](values.md#the-six-types), broken before an operator or after it.

## Typing the symbols

Type what is in the second column. The editor extension and the playground
turn it into the symbol at once, and `code format` does in a file written
anywhere else, so a file on disk holds the symbols themselves.

| Symbol | Type | macOS | Linux, with a Compose key | Code point |
|---|---|---|---|---|
| `≠` | `!=` | `⌥ =` | `Compose / =` | 2260 |
| `≤` | `<=` | `⌥ ,` | `Compose < =` | 2264 |
| `≥` | `>=` | `⌥ .` | `Compose > =` | 2265 |
| `…` | `...` | `⌥ ;` | `Compose . .` | 2026 |
| `∈` | `\in` | Character Viewer | by code point | 2208 |
| `∉` | `\notin` | Character Viewer | by code point | 2209 |
| `∪` | `\union` | Character Viewer | by code point | 222A |

The macOS keys are those of a US keyboard, and its Character Viewer is
`⌃ ⌘ Space`. By code point, on a Linux desktop: `Ctrl Shift U`, the number,
`Enter`. On Windows every one of them is in the panel `Win .` opens, under
Symbols, among the mathematical ones.

**Operand rules.** Ordering (`< > ≤ ≥`) is Number-only — strings included,
comparing them is an error. Equality (`= ≠`) is the opposite: defined for any
two values, so mismatched types are simply unequal — see
[Equality](values.md#equality) for how it reads a container. `- * /` require Numbers;
`and`/`or`/`not` require Bools; a type mismatch is an error, in both modes.
`+` is the exception — see below. Division by zero is an error too, and
so is any result too large for a Number (past about 1.8 × 10³⁰⁸): `the result
is not a finite number`. Every Number is finite, since JSON has no way to
spell an infinity or a NaN. A number *written* too large — in the source, or
in text `json` reads — is an error as well. A result too *small* for a Number
is 0.

So is a whole number written in more digits than a Number keeps, which is
about 16: `x = 9007199254740993` is refused, because the program would hold
9007199254740992. An identifier that long is a String. In text it is `json`'s
`Parse` that refuses it, or answers a String if asked. A longer one that a
Number holds exactly is fine, and is written in all its digits:
`"$n"` of 2^60 is `1152921504606846976`. A number with a point is approximate
and is never refused for it.

"An error" here means what it means everywhere in this language: the handler
ends and what went wrong is its answer, an `Exception`. See
[Errors](errors.md).

`+` is overloaded by operand type:

```code
assert 1 + 2 = 3
assert "a" + "b" = "ab"
assert "n=" + 3 = "n=3"          | a string on either side: the other operand
assert 3 + "!" = "3!"            | renders as it would inside "$…", and joins
assert [1] + [2] = [1, 2]        | two arrays concatenate
assert [1, 2] + 3 = [1, 2, 3]    | one array: the other side is an element
assert 0 + [1, 2] = [0, 1, 2]    | appended or prepended by which side it's on
assert {a = 1} + {b = 2} = {a = 1, b = 2}      | two objects merge
assert {a = 1, b = 2} + {a = 9} = {a = 9, b = 2}   | right wins, in place
```

A `Str` on either side wins over everything except a container: `"x" + [1]`
is still `["x", 1]` (the array-element rule below), and `"x" + {a = 1}` is
still an error — an object has no bare form to splice in. So is null: `"x" +
null` would write "null" where a name was meant. Ask first, or put the value
inside the text where null is to be seen: `"x$it"` is `xnull`. Otherwise the
non-string operand is rendered exactly as `"$it"` would render it and the
two are joined.

The two containers each combine with themselves, and neither borrows the
other's rule. A field both objects name takes the **right** value in the
**left** position, and merging is one level deep, never recursive. The
position rule is about what `loop` and printing show, not about identity:
[equality goes by field name](values.md#equality). There is no one-object-operand form to match the array one:
an array can absorb any value as an element, but an object has no key to
file a bare value under, so `{a = 1} + 3` is an error. With one array and
one object, the array rule wins and the object is simply an element.

Merging is how you copy a particle and change a field, which is the shape
most handler chains want:

```code
received = Message { from = "ada", text = "?" }
edited = received + {text = "ok"}
assert edited = Message { from = "ada", text = "ok" }
```

`name += expr` is exactly `name = name + expr`, so it means whatever `+`
means for those values. It is a statement form only, and like a bare
assignment it needs an existing binding.
