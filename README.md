# code

A small language with six JSON-shaped value types, one loop, no functions,
and two output modes that are required to behave identically: the
interpreter, and `code build`, which compiles through LLVM to a native binary.
`code run` builds the program and keeps the build, so a run starts at native
speed; it interprets where it cannot build.

```
user = { name = "ada", wins = [1, 2, 3] }

link "arrays.so" as arrays
emit Length { value = user.wins } to arrays get n
assert n.value = 3

name = user.name
rounds = n.value

link "console.so" as term
emit Print { value = "$name won $rounds rounds" } to term
```

> **Working on this repo (human or AI)?** Read [`AGENTS.md`](AGENTS.md) first —
> build/test invariants, the native-module ABI, both hosting models, and the
> hard-won gotchas that are not derivable from the source.

An earlier, different language that shared the name is archived on the
[`archive-old-language`](https://github.com/codelovesme/code/tree/archive-old-language/old) branch.

## Contents

- [Running it](#running-it)
- [The language](#the-language)
  - [Comments](#comments) · [Values](#values) · [Bindings and scope](#bindings-and-scope)
  - [Strings and interpolation](#strings-and-interpolation) · [Operators](#operators)
  - [Equality](#equality) · [Reading members](#reading-members) · [Setting a part](#setting-a-part) · [assert](#assert)
  - [if and blocks](#if-and-blocks) · [loop](#loop)
  - [Particles](#particles) · [emit](#emit) · [∈](#-1)
  - [Optional type contracts](#optional-type-contracts) · [Data types](#data-types)
- [Handlers](#handlers)
- [Errors](#errors)
- [Modules](#modules)
- [Tests](#tests)
- [One canonical layout](#one-canonical-layout)
- [What the language deliberately does not have](#what-the-language-deliberately-does-not-have)
- [The two output modes](#the-two-output-modes)
- [Contributing](#contributing)
- [Repository layout](#repository-layout)

## Running it

On Linux (x86_64, ARM64), one line installs the newest release. On macOS, see
[below](#macos-and-windows):

<!-- first-steps: .github/workflows/install-check.yml runs these blocks as written -->
```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh && ~/.local/bin/cdlvsm install code
```

It installs [cdlvsm](https://github.com/codelovesme/cdlvsm), the small tool that
installs and upgrades Code, and then Code itself, all under `~/.local`.

### First program

```sh
~/.local/bin/cdlvsm-code init hello
cd hello
~/.local/bin/cdlvsm-code install console
cat > main.code <<'CODE'
link "console.so" as term
emit Print { value = "Hello, Code!" } to term
CODE
~/.local/bin/cdlvsm-code run
~/.local/bin/cdlvsm-code build --release
./build/hello
```
<!-- /first-steps -->

`run` and the built program each print `Hello, Code!`. The opening example
additionally needs `cdlvsm-code install arrays`. Native compilation needs a
system C compiler (`cc`); downloading needs `curl`.

### The command's name

Visual Studio Code also calls its command `code`, so the language is installed
as **`cdlvsm-code`** and leaves your editor's command alone. If `~/.local/bin`
is on your `PATH`, `cdlvsm-code` is enough; the installer says so when it is
not. `cdlvsm install code --link` adds the bare name `code` as well. In the
reference commands below, `code` means the language.

For Visual Studio Code there is [an extension](editor/vscode/README.md); for
Neovim, Helix and Zed, [a few lines of setup](editor/README.md).

### macOS and Windows

Packages for macOS (Apple silicon) and Windows (x86_64, ARM64) come with every
minor release; the small ones after it can be for Linux only. The newest is
v2.41.1, so name it. On macOS:

```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh && CDLVSM_CODE_VERSION=v2.41.1 ~/.local/bin/cdlvsm install code
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.ps1 | iex
$env:CDLVSM_CODE_VERSION = 'v2.41.1'
& "$env:LOCALAPPDATA\cdlvsm\bin\cdlvsm.exe" install code
```

A new terminal then has `cdlvsm-code`. `code run` needs nothing else;
`code build` links with Visual C++, so it needs the C++ build tools of Visual
Studio. Every module is there for Windows except `pty` and `tty`, which are
for Unix terminals.

### By hand

Each [release](https://github.com/codelovesme/code/releases) has a tarball per
platform, `code-<version>-<platform>.tar.gz`. Keep the extracted `code` launcher
and `code-driver` together. This README describes the source on `main`, which
can be ahead of the newest release.

### Build from source

You need Rust and LLVM 17:

```sh
cargo build --release --workspace # target/release/code-launcher + code
cargo test --workspace       # runs every tests/*.code fixture in both modes
```

### Command reference

```sh
code init                                  # scaffold here; `code init demo` in ./demo
code run program.code                      # run a file (built and cached first)
code run                                   # ...or a project: ./main.code
code run --interpret                       # interpret instead (CODE_RUN=interpret)
code run --no-check                        # run it even with an error `code check` can prove
code run program.code -- notes.txt --all   # words for the program: `env`'s Args reads them
code build program.code                    # -> ./build/program
code build                                 # -> ./build/<this directory>
code build --no-check                      # ...and the same for a build
code build program.code --target wasm      # -t; exe | shared | static | wasm
                                           # ...also writes host.mjs beside it
code build program.code -o out/thing        # --output is the same flag
code build program.code --release          # -r; -O2, the default is unoptimized
code test                                  # run every fixture in ./tests
code check                                 # static handler diagnostics as JSON
code handlers                              # describe source and linked modules as JSON
code doc                                   # the same as a page to read, doc.html
code repl                                  # run what you type, line by line
code test tests/parser.code                # ...or just the ones you name
code format src/ program.code              # canonical layout, rewritten in place
code format --check tests/                 # writes nothing; non-zero if any differ
code install console                      # fetch a module into ./.code/modules
code install dom --platform wasm32         # ...the archive a browser build links in
code list                                  # what's installed
code uninstall console
code --help                                # or `code help build`, `code build -h`
code --version
```

`run` and `build` take either a **file** or a **directory**, and default to
`.`. A directory means its `main.code`. Artifacts always go in a `build/`
directory beside what you named, called after it — `code build src/x.code`
writes `src/build/x`, `code build demo` writes `demo/build/demo` — so a build
is never loose next to the source and deleting one is deleting one
directory.

`code init` writes three files and nothing else: a `main.code` that **runs
as written** (the obvious template prints, printing needs a module, and a new
project whose first act is a failed `link` is a bad first minute), an empty
`.code/lock.json` — `.code/` is what marks the project root that `link` and
`code install` resolve against — and a one-line `.gitignore` for the
installed binaries and `build/`, keeping the committed lockfile and dropping
what it can reproduce. An existing file is a
refusal, never a merge.

The LLVM backend is a Cargo feature (`llvm`, on by default). Without it you
get an interpreter-only build — which is what
[`crates/code-wasm`](crates/code-wasm) is, the engine behind the
[playground](https://codelovesme.github.io/code). `code build` also needs a
system `cc` at runtime, since it hands off final linking.

## The language

### Comments

`|` to end of line. One character, because there is nothing to tell it apart
from — `|` is not an operator in this language.

```
| this is a comment
x = 1 - 2
```

### Values

Six types, exactly JSON's: **Number** (an f64), **String**, **Boolean**,
**Null**, **Array**, **Object**. Every value is one of them. A `type` names a
set of such values (see *Data types*) and adds no seventh, and nothing a label
says changes what a binding holds — it holds whatever it was last assigned.
Those six names are what `∈` tests at bottom, what a type mismatch reports,
and the only names a particle may not be given.

That correspondence is a commitment, not a coincidence: **the set is closed,
and it stays JSON's.** New capability is expressed *with* these six rather
than beside them — a particle is an Object carrying a `_class` field, a
linked native module's alias is an Object of its constants, a core handler's answer is
an Object. There is no seventh type coming, and the two containers stay two:
folding Array and Object into a single ordered map was considered and
rejected (`docs/todo/README.md`), because `+`, serialization and the native
layout all still have to ask which one they are holding.

```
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

```
header = "Content-Type"
request = {
  url = "https://example.com",
  "X-Count" = 3,
  "$header" = "application/json"
}
assert request["Content-Type"] = "application/json"
```

One rule underneath the three spellings: a key is a *name*, and a name is
text. Values are any expression, so unlike strict JSON an object literal can
reference variables — and since 2026-08-29 so can a key.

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

```
nums = [
  1,
  2
]
```

### Bindings and scope

`name = expr` is the whole of it: it assigns the visible binding of that
name, and introduces one in the current scope if there is none.

**Nothing may shadow a name already in scope.** That is what makes one form
enough — the two readings are never both available, so no keyword has to
choose between them and no reader has to work out which happened. There was a
`let` until 2026-09-09, and forbidding the shadow is what retired it.

A declaration may carry a type, and so may an object field or a handler's
field list:

```
port ∈ Number = 8080
request = { url ∈ String = "https://example.com", retries ∈ Number = 3 }

Greet { who ∈ String } =>
    return Greeting { text ∈ String = "hello, $who" }
```

Annotations are [static contracts](#optional-type-contracts), not conversions
or runtime checks. `code check` diagnoses a statically known mismatch such as
`port ∈ Number = "8080"`, and a label holds for as long as its variable does:
`port = "eighty"` ten lines on is one too, and so is a value of another type that
reaches `port` through another variable. `code run` and `code build` refuse it
before anything runs or is written. With `--no-check` that assignment runs and
`port` holds a String. This differs from changing a binding's inferred type
later, which is refused with that flag too (see [Data types](#data-types)).
Use `∈` as an *expression* when you want to test the actual value:

```
assert port ∈ Number
```

```code
x = 1
if true
    x = 2        | reaches out: `x` is visible here
assert x = 2

if true
    inner = 9    | not visible outside, so this introduces one
    assert inner = 9
| `inner` is gone here, and naming it is an error
```

The one place the rule can bite through no fault of the line's author is a
**binder** — a handler's field list, a loop's variables, a `get`. Those names
come from the particle or the container, not from whoever wrote the line, so
`as` is there to rename them:

```code
email = "the file's own"

Change { email as e } =>
    return R { who = e }
```

Without the `as`, that handler is refused before the program runs — by both
output modes, so neither accepts what the other rejects.

### Strings and interpolation

`$name` inside a double-quoted string splices that variable in. Escapes are
`\n`, `\t`, `\r`, `\"`, `\\`, `\$` for a literal dollar sign, and `\u{…}` for any
character by its code point, in one to six hex digits: `"\u{e9}"` is `"é"`, and
`"\u{200b}"` is a space of no width that a reader can see is there. Only
`\u{0}` is refused, since a text ends at its first zero.

```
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
`"$total."` is `"3."`. What is read is a *path*, never a whole expression —
there is no `"$a + b"` and no `"$items[0]"`.

A **String** splices in bare; every other type renders as compact JSON, which
means a string *nested* inside an interpolated array or object keeps its
quotes, and its control characters are escaped, so the text is JSON a reader
takes back. Interpolation is total — no value is uninterpolable.

```
s = "hi"
arr = [1, "a"]
whole = 3
assert "$s" = "hi"
assert "$arr" = "[1,\"a\"]"
assert "$whole" = "3"          | numbers: shortest form that round-trips, whole ones in full
```

### Operators

| Tier | Operators | Notes |
|---|---|---|
| `or` | `or` | short-circuits |
| `and` | `and` | short-circuits, binds tighter than `or` |
| `not` | `not` | prefix |
| comparison | `=` `≠` `<` `>` `≤` `≥` | **non-associative** |
| `∈` | `∈` `∉` | see [∈](#-1) |
| additive | `+` `-` | |
| multiplicative | `*` `/` | |
| unary | `-` | negation |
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

#### Typing the symbols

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
[Equality](#equality) for how it reads a container. `- * /` require Numbers;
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

"An error" here means what it means everywhere in this language: the frame
ends and answers with an `Exception`, rather than the program stopping. See
[Errors](#errors).

`+` is overloaded by operand type:

```
assert 1 + 2 = 3
assert "a" + "b" = "ab"
assert "n=" + 3 = "n=3"          | a string on either side: the other operand
assert 3 + "!" = "3!"            | renders as it would inside "$…", and joins
assert "x" + null = "xnull"
assert [1] + [2] = [1, 2]        | two arrays concatenate
assert [1, 2] + 3 = [1, 2, 3]    | one array: the other side is an element
assert 0 + [1, 2] = [0, 1, 2]    | appended or prepended by which side it's on
assert {a = 1} + {b = 2} = {a = 1, b = 2}      | two objects merge
assert {a = 1, b = 2} + {a = 9} = {a = 9, b = 2}   | right wins, in place
```

A `Str` on either side wins over everything except a container: `"x" + [1]`
is still `["x", 1]` (the array-element rule below), and `"x" + {a = 1}` is
still an error — an object has no bare form to splice in. Otherwise the
non-string operand is rendered exactly as `"$it"` would render it and the
two are joined.

The two containers each combine with themselves, and neither borrows the
other's rule. A field both objects name takes the **right** value in the
**left** position, and merging is one level deep, never recursive. The
position rule is about what `loop` and printing show, not about identity:
[equality goes by field name](#equality). There is no one-object-operand form to match the array one:
an array can absorb any value as an element, but an object has no key to
file a bare value under, so `{a = 1} + 3` is an error. With one array and
one object, the array rule wins and the object is simply an element.

Merging is how you copy a particle and change a field, which is the shape
most handler chains want:

```
edited = received + {text = "ok"}
```

`name += expr` is exactly `name = name + expr`, so it means whatever `+`
means for those values. It is a statement form only, and like a bare
assignment it needs an existing binding.

### Equality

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

It compared by position until 2026-09-09, which was less a decision than the
representation showing through. It cost real time: a module that rebuilds a
result out of JSON hands the fields back in whatever order its parser chose,
and an otherwise correct `assert v = { a, b }` failed on nothing at all.

### Reading members

`.field` and `[index]` read. Written on the left of `=` they set one part of
a variable's value instead — see [Setting a part](#setting-a-part).

```
point = { x = 1 }
nums = [10, 20]
assert point.x = 1
assert nums[0] = 10
assert nums[1 - 1] = 10          | the index is an expression
```

Three different rules, deliberately:

- **Wrong operand type is an error.** `.` requires an Object; `[]` requires
  an Array, an Object or a String. `5[0]` and `"abc".length` both fail loudly
  rather than quietly answering null — loudly meaning the frame ends with an
  `Exception` (see [Errors](#errors)), not that the program stops.
- **An absent member is null.** `obj.nope`, `obj["nope"]`, `nums[99]`, a
  non-Number index into an array, a non-Str key into an object — all null.
  The operand type was right; the lookup just found nothing.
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

### Setting a part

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

### assert

`assert <expr>` continues if the expression is `true` and fails otherwise. A
non-Bool is an error, not a falsy value — a condition is a Bool here, and
nothing converts.

Failing does not necessarily end the program: inside a handler it ends that
handler, which returns an `Exception` (see [Errors](#errors)). At the top
level, where there is no handler to end, it does end the program.

```
assert 1 < 2
assert [1, 2] = [1, 2]
assert not false
```

Programs are otherwise silent — there is no print statement in the language
(see [emit](#emit)) — so `assert` is how a fixture states what it means. Every
file in [`tests/`](tests) is a real program that asserts its own expectations.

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
handler's answer, and says where it came from in [`at`](#errors).

### if and blocks

```code
if x < 10
    ...
```

**A block is the indented run of lines under its header.** There are no
braces on it: `{ }` means an object, everywhere, and nothing else. The body
ends where the indentation goes back.

There is **no `else`**, and there never will be. The condition is read for
its condition, which must be a Bool. The body is a scope, following the
[bindings and scope](#bindings-and-scope) rule above.

A block may hold its one statement on the header's own line, after a comma:

```code
if score ≥ 90, return G { letter = "A" }
if score ≥ 80, return G { letter = "B" }
return G { letter = "F" }
```

which is what makes a run of guards writable. With no `else`, that run *is*
the multi-way conditional here.

**Indentation is structure only outside brackets.** Once inside `{`, `[` or
`(`, the closer is what ends the construct, so a multi-line literal lays
itself out however it reads best and nothing it does opens or closes a
block:

```code
emit Store {
    key = "user_" + email,
    value = found
} to store get written
if not written
    return Unavailable {}
```

Blank lines and comment-only lines never open or close a block either, so a
comment can sit wherever it reads best. Indent with spaces: a tab is not a
width, it is a request that every reader's editor agree about one.

**A newline separates; a comma is how you stay on one line.** That is the
whole rule, and it is the same in all four places a list of things appears:

```code
a = 1, b = 2                     | two statements
if x, return Y {}                | a header and its body
{ a = 1, b = 2 }                 | an object's fields
[1, 2, 3]                        | an array's elements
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
{ a = 1, b = 2 }        | one line: the comma separates

{                       | across lines: the newline does
    a = 1
    b = 2
}

{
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

### loop

One iteration construct, in three shapes.

**Over a container** — an Array or an Object:

```code
loop item over [10, 20, 30]
    ...
```

With two names, the first is the **key** and the second the value. The law is
`X[k] = v` for either container, so an array yields a zero-based Number key
and an object yields its field name:

```
loop i, color over ["red", "green"]    | i = 0, 1
    ...
loop name, score over { alice = 10 }   | name = "alice"
    ...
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

```
link "arrays"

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
nested. `get` now means one thing in the language: an [emit](#emit)'s
answer.

`break` exits the innermost loop, `continue` starts its next iteration. Both
reach out through any number of enclosing `if` bodies — they act on the
enclosing *loop*, not the enclosing block. Outside a loop, either is a parse
error.

### Particles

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

### emit

There is no print statement, no file I/O, and no core library of functions.
The way a program reaches the outside world is to `emit` a particle to a
handler:

```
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
  [`Linked`](#linked) (whether this run is a module somebody linked, rather
  than a program of its own). Every
  core result comes back as a *particle*, never a bare value.
- **Length** belongs to `arrays` and `strings` (Unicode characters).
  Install/link the appropriate module. Core does not handle `Length`;
  old calls answer null as an unhandled class. Index-context `length`
  remains a language operation.
- **`to this`** dispatches to a handler the program
  [defines itself](#handlers).
- **`to <alias>`** dispatches to a [linked module](#modules).
- **`get <name>`** binds the result. Without it the result is discarded —
  `get` is optional, and an emit sent for its effect names nothing; `get _`
  says the same thing out loud, and binds nothing, so it may be written on
  any number of lines.

`get` also takes a **field list**, the same one a
[handler](#handlers) declares — the two sides of an emit ask the same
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
`n is Exception` — see [Errors](#errors)).

Dispatch is by the particle's runtime `_class`, not by the name written at
the call site — so a particle built elsewhere and passed in a variable
dispatches to the same handler.

A bare uppercase name is the empty particle of that class, here as anywhere
else: `emit Timestamp to core` is exactly `emit Timestamp {} to core`. See
[Particles](#particles).

Note `get` is not `as`: `get` names the *result of an emit*, while `as` names
a *linked module* — or, inside a field list, renames one field.

### ∈

`expr ∈ Type` asks whether a value is in a type: a set of values. **`∉` asks
the opposite**, and is exactly `not (expr ∈ Type)`: the parser builds that
tree, so there is no second rule to keep in step.

**One of the six** every value is, also available in the labels checked by
`code check`:

```
assert 3 ∈ Number
assert "hi" ∈ String
assert true ∈ Boolean
assert null ∈ Null
assert [1] ∈ Array
assert { a = 1 } ∈ Object
```

**Any other type**: `Any`, `Particle`, a `type` the program declares, or a
label written right there (see *Data types* below):

```
assert "red" ∈ Color
assert "green" ∈ "red" ∪ "green"
assert [1, 2] ∈ Array of Number
```

A name that is no type is refused before the program runs. It is often a
class, and that is the other question:

### is

`expr is Name` asks which class a particle has: true when `expr` is an object
whose `_class` is that name, false for anything else, never an error. **`is
not` asks the opposite.**

```
emit Timestamp to core get t
assert t is TimestampResult
assert t is not Exception
assert 5 is not Exception
```

A particle has no type of its own: `Point { x = 1 }` builds an ordinary object
whose `_class` field holds `"Point"`, and `is` asks about that one field. So **a
type and a class may share a name** and never meet:

```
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

### Optional type contracts

`∈` can also annotate a binding or handler field. The annotation is a gradual,
development-time contract rather than a runtime coercion:

```code
port ∈ Number = 8080
Greet { who ∈ String } =>
    return Greeting { text = "hi $who" }
```

A label says what is inside, to the last field. An object is labelled by its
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

### Data types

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
   only on its own line.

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
| the same handler given `Point { x = 1, y = 2, z = 3 }` | accepted: a handler's type is open | 2 |
| `Point { x, y ∈ Number ∪ Null } =>` given `Point {}` | accepted: no label says nothing, and `Null` is admitted | 2, 4 |

What is not a name and can give several types has all of them from the start:
a list written with several types in it — `["Hi ", { tag = "b" }]`, the shape
of a page's children — or a handler that answers `Allowed` on one path and
`Refused` on another. An empty list (`[]`) takes the type of what first joins
it.

`code check` works these types out over the whole program, following values
wherever they flow (`b = a`, a list, a particle sent to a handler and what the
handler answers). `code run` and `code build` refuse what it refuses. What it
knows is also what lets compiled code keep a field at a fixed place
(ticket 122).

A type is a set of values, and a label names one. Beyond the six types and
`Any`:

```code
type Color = "red" ∪ "green" ∪ "blue"
type Element = { tag ∈ String, children ∈ Array of (String ∪ Element) }
type PointParticle = { _class ∈ "Point", x ∈ Number, y ∈ Number }
type Size = 1 ∪ 2 ∪ 3
```

- **`type Name = <label>`** gives a label a name, for labels and `∈` alike.
  It is the whole program's: a linked file's types are its program's too,
  and a name may be defined once. `type` is a word only at the start of a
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
  what else it has may be read and written, as with a value that has no label:
  a field that is not there reads as null.
- **A particle is an object with a `_class`**, so the particles are a type:
  `Particle`, predefined as `{ _class ∈ String, … }`. One class of them is a
  type like any other, `_class ∈ "Point"` being the set of one name. The
  class's name alone is no type: a variable that holds a `Greeting` is
  labelled `{ _class ∈ "Greeting", … }`. Any particle may be asked its
  `_class`, whether its label names it or not.
- **It is never a variable.** `3 ∈ xs` is refused: whether a list holds a value
  is `arrays`' `Contains`.

Building a particle is not checked against a type: `Point { x = 1 }` is the
object it spells, and the label of the handler it is sent to checks it where
it is used. At run time `∈ Type` asks the same question as `code check`, with
the same answer.

**A label takes the place of the first value.** What it says holds at every
assignment, `+=` and part write (`p.x = …`), and on an object's field, a
`get`'s and an answer's: a handler that answers one class with a field of
several types says so where it returns it.

```
Find { key } =>
    if key = "n", return Found { value ∈ Number ∪ String = 1 }
    return Found { value = "text" }
```

`code check` validates annotations when the value is statically knowable. It
also checks statically known local emits against the handler's field list: a
field of another type, at the field in the emit, and a labelled one that is
left out. Both say where the label is (`declared_at`), which may be in another
file. A label never coerces a value, and on a variable it adds nothing at run
time. A particle that is not known before the run is asked where it enters the
[handler](#handlers).

`code check --write-types` writes labels into a program: one on every handler
field that has none, from what the program sends it, and `∪ Null` on every
label some value leaves out. With `CODE_OBSERVE=<file>` set, a run writes down
what arrives, and `--observed <file>` adds that. Labels from before v3, when
null fitted every one of them, are brought up to date this way.

An emit to a linked module is checked the same way, against the module's own
**contract**: the handlers it has, the fields each takes and their types, and
the class and fields of the answer.

```
emit Pritn { value = "hello" } to term        | no handler 'Pritn' (try 'Print')
emit Contains { value = s } to strings get r  | 'search' is missing
emit Trim { value = 5 } to strings get r      | 'value' expects String
emit Trim { value = s } to strings get { v }  | the answer has no 'v' (try 'value')
```

The contract comes with the module and is kept in `.code/lock.json`, so it is
the one of the version installed. Every module published here has one. A
module without one is not checked, and `code check` says so in one
`unchecked-module` warning. The editor extension's language server does not
look at these emits yet; `code check` does.

It also reports everything `code run` and `code build` refuse before the first
statement, whether they check or not, each at the name it is about. They stop
at the first; `code check` lists them all:

| `code` | Refused |
|---|---|
| `undefined-variable` | a name nothing visible here has been given |
| `shadowed-name` | a `get`, a loop or a handler's field taking a name already in scope |
| `unknown-target` | `emit … to name` where nothing is linked as `name` |
| `no-base` | `emit … to base` in a file nothing links |
| `duplicate-link` | a second `link … as name` |
| `duplicate-handler` | a second handler for one class |
| `type-definition` | a `type` defined twice, or that is itself with nothing around it |
| `type-change` | a name given a value of another type than it started with |

An operation that cannot succeed is an `impossible-operation`, in the words
the run would have for it: `name * 2` where `name` is only ever a text,
`n.field` of a number, `if n`, `loop … over 5`. Only what is proven is told of:
a variable the check has seen every value of, or a labelled field. Nothing is
said of null, of `Any`, or of what a module answered.

And it warns of what is allowed and is most likely a slip. Nothing is refused
for a warning:

| `code` | Pointed out |
|---|---|
| `absent-field` | a field read from a value written out in the file that never has it, or taken from the answer of a handler that never gives it: `user.nmae` reads as null |
| `unread-change` | `fish.x = 99` in `loop fish over fishes`, or on a handler's field, when nothing reads `fish` after it: it is a copy that changes, and `fishes[i].x = 99` is what was meant |
| `unknown-class` | `r is Quotiant`, where nothing is one and something is a `Quotient`. A class that is near no other is left alone, since it may come from anywhere |

A file that cannot be read as Code at all, or a `link` that leads nowhere, is
one `load-error`, with its place like any other.

**`code run` and `code build` make that same check first**, and refuse a
program with an error that can be proven before it runs:

```text
error: field 'port' expects Number, but the statically known value is String [type-mismatch]
 --> main.code:1:1
  |
1 | port ∈ Number = "8080"
  | ^
```

A label the program then contradicts, or a particle sent to a handler that is
not there, is a mistake nobody means, and this is the moment it costs least.
Only what is proven is refused: a dynamic particle is valid as ever, and one
that reaches no handler answers null.

`--no-check` skips the check, for a program that cannot be put right today. A
program `code run` has already built is not checked again, so a second run
starts as fast as it did.

## Handlers

A handler is the only thing in the language that resembles a function, and
`emit` is the only way to reach one. Core provides three; a native module
provides its own; and a program can define its own with `=>`:

```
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

**The field list is the type of what the handler takes**, and that type is
open. `Point { x ∈ Number, y ∈ Number } =>` takes a
`{ _class ∈ "Point", x ∈ Number, y ∈ Number, … }`:

- A field with a label has to be there and in its type. One that may be left
  out says so, `y ∈ Number ∪ Null`; null counts as left out.
- A field without a label says nothing: it may hold anything, and is null when
  the particle has none.
- A particle may carry more than the list names. Nothing is said about it, and
  the body does not see it: the same particle may be sent to several handlers
  that each read a part of it.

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
```

**`as` renames a field for the body.** The field's own name is the sender's:
it has to match what the particle carries. The name the body reads it under
is the reader's, and a body is entitled to a word that fits it:

```code
DoChangePassword { email, current as current_password, password as new_password } =>
    ...
```

The sender still sends `current` and `password`. Renaming rather than
adding: only the new name is in scope, so `current` is undefined in that
body. The same field list, and the same `as`, is what `get { … }` uses on
the other side of an [emit](#emit).

The rest of the rules:

- **Top level only**, like `link` — dispatch is one program-wide table, and
  a linked source file's handlers join it: `to this` reaches a handler in any
  of a program's files, whichever of them links which. A second definition of
  the same class is an error.
- **`return` must yield a particle**, so every result has a class to test
  with `∈`. A body that never returns yields null, which is fine: plenty of
  handlers exist for their effect rather than their answer.
- **No matching handler is null**, not an error — the same answer `to core`
  and a native module give. Emitting is not a demand: whether to act on a
  particle is the recipient's business, so a class nothing handles simply
  produces nothing. This reversed on 2026-08-28; see
  [`docs/todo/errors-as-particles.md`](docs/todo/errors-as-particles.md) for
  the model it is the first step of.
- **The body's enclosing scope is the top level**, never the caller's. It
  reads and reassigns top-level bindings and linked module aliases (it must:
  `link` is top-level too, so otherwise a handler could never print), but a
  caller's locals are invisible to it. It sees the names declared above the
  handler in its file and not the ones below, so state goes above the handlers
  that use it. Ordinary scope rules apply inside.
- **A handler's depth is bounded** — see below.

### Recursion, to a bound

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

### Watching an interaction: `Trace`

A program that defines `Trace` is handed one particle after each
**interaction**: everything that happened because of one thing arriving at the
top of the program. That is a top-level `emit`, or a particle a module pushed
(a request at a door, a timer's tick). A program that does not define it
records nothing. There is no flag and nothing to link. Where a trace goes is
the handler's own business:

```code
Trace { root, started, ms, ok, steps, dropped } =>
    if ms > 250
        emit Print { value = "slow: $root.class took $ms ms" } to console
```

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
[`docs/todo/trace-handler.md`](docs/todo/trace-handler.md).

## Errors

A runtime error does not end the program. It ends the **frame** — the handler
it happened in — which returns an `Exception` instead of whatever it meant to
return.

```code
Divide { a, b } =>
    return Quotient { value = a / b }

emit Divide { a = 10, b = 0 } to this get r
assert r is Exception
assert r.message = "division by zero"
```

`∈` is the whole check. There is no `try`, no `catch`, and nothing new to
learn, because an `Exception` is an ordinary particle:

```
Exception { source, message, innerException, at, handler }
```

`source` names who could not do the work — `"core"` for the language's own
failures, the module's own name for a module's. It is the one field worth
branching on; `message` is prose for a person to read. `innerException`
carries the failure underneath this one, or null. `at` is the statement in
your own code that failed, as `"main.code:12:5"` (file, line, column), and
`handler` the class of the handler it is in — worth putting beside `message`
in a log. A module's own Exception has neither. Passed on as it is, an
`Exception` keeps the place where it first happened.

**Receiving one is not itself an error.** There is no automatic propagation: if
something you emitted to returns an `Exception` and you do not look, you carry
on from where you were.

```code
Outer { } =>
    emit Divide { a = 1, b = 0 } to this get r   | r is an Exception
    emit Print { value = "still here" } to term   | and this still runs
    return Report { inner = r }                   | pass it on, or don't
```

Only the frame where the failure happened unwinds — which makes this a
result-returning model rather than exceptions with unwinding, closer to a
`Result` than to try/catch.

**All three emit targets answer the same way.** A handler you wrote, a linked
module, and `core` each return an `Exception` when they cannot do the work.
None of them can end your program; a module in particular is held to that as a
hard rule (see [Modules](#modules)).

**At the top level there is no frame to return into**, so a failure there ends
the program with a non-zero status — which is what "returned an `Exception`
from the outermost call" amounts to.

```code
assert 1 = 2        | error: assertion failed, and the program stops
```

### A field that is not there

A particle without a field and one whose field is null are the same particle to
whoever takes it. A handler's label asks for one that is there (see
[Handlers](#handlers)); where nothing asks, it reads as null — exactly as
`.field` does everywhere else — and the handler runs and answers on that basis.

### What still ends the program before it starts

Errors found before the first statement runs are refusals, not values: a parse
error, an undefined name, a `link` that cannot be resolved, a duplicate
handler. Both output modes refuse the
same programs, and refusing early is preferred to failing halfway through,
after a program has already had effects.

## Modules

**Code modules** are `.code` files. **A module's names are its own** — all of
them. What a link reaches is the module's *handlers*, and nothing else.

If an unavailable variable is declared at the top
level of another linked source file, the pre-run error names the declaring file.
This is a visibility hint; it does not make the binding accessible across
module boundaries.

```code
| greeter.code
greeting = "hello"

Greet { who } =>
    return Reply { text = greeting + " " + who }
```

```code
link "greeter"

emit Greet { who = "ada" } to this get r
assert r.text = "hello ada"
```

`as` still names the link, and the alias is an **empty object** — a field off
it answers null the way any missing field does:

```code
link "greeter" as m
assert m = {}
assert m.greeting = null
```

There was an `export` keyword until 2026-09-09. A survey of every program
written in this language found no file that read another's exported name:
each one either read it inside its own file, where `export` meant nothing, or
did not read it at all. So the keyword went, and with it the question of
which half of a module is public.

**A link has a direction, and now it is a wall in both directions.** A module
cannot name anything in the file that linked it, and does not know it was
linked at all; nothing of its own travels up either. Its one way back up is
`emit ... to base`, which reaches handlers, never names — and only those
written in the file that linked it. A handler in another file the same
program links is reached with `to this`, and `to base` answers null for it.

That world is the module's, and it is where its handlers live:

```
| counter.code
count = 0                     | private, and it survives the link

Bump { by } =>
    count = count + by            | the file it was written in
    return Bumped { total = count }
```

```
link "counter"
emit Bump { by = 2 } to this get r
assert r.total = 2
```

A handler belongs to the file it was written in, and that file's top level
is its whole world — still there long after the `link` that ran it, because
the statements are over and the handlers are not. Two modules can each keep
a `count` and neither can reach the other's.

`link` is top-level only for a source module. Cycles and duplicate links
are errors. (An *module* may also be linked from inside a handler, while
the program runs — see [Linking while the program runs](#linking-while-the-program-runs).)

**Native modules** are shared libraries that provide handlers, written in C
against [`src/code_abi.h`](src/code_abi.h) or in Rust against the
[`code-native`](https://crates.io/crates/code-native) crate. They require an
alias, and are reached by `emit`:

```
link "native_modules/console.so" as term
emit Print { value = "hello" } to term get r
assert r.value = 5                | bytes written

link "native_modules/math.so" as m
emit Sum { value = [1, 2, 3] } to m get n
assert n.value = 6
```

### A page of the handlers

`code doc [path]` writes `doc.html` (`-o` names another file, `-o -` prints
it): every handler of a project and of the `.code` modules it links, in source
order, with the fields it takes, what it answers and the comment lines right
above it. An empty comment line starts a paragraph, `` `backticks` `` are code,
and a paragraph indented by two spaces keeps its lines. The same source gives
the same bytes.

Handed a module's `module.json` instead, it writes the module's page. The
site's own module pages are made so, from the newest release.

### Trying a line

`code repl` runs what you type, line by line, in the directory you are in:

```
> x = 20
> x + 1
21
> Double { n } =>
...     return Doubled { n = n * 2 }
...
> emit Double { n = x } to this
Doubled { n = 40 }
> x = "text"
error: 'x' holds a Number and is given a String here — a name keeps the type it starts with …
```

A name keeps its value for the lines after it, a value on its own is shown,
and so is the answer of an `emit` that nothing `get`s. An error is reported
and the session goes on with what it had. A line that ends in `=>`, and an
`if` or a `loop`, waits for its body, which an empty line ends. The rules are
those of a file: what a line adds is checked before it runs. One thing
differs: a handler or a `type` given again takes the place of the first.

`link` works as in a file, and what a module sends by itself, a timer that
goes off, reaches its handler while nothing is typed. A `.code` file is read
once, when it is linked. The session always interprets; both ways of running
are held to the same behaviour. `exit` or ctrl-D leaves. Lines can come from a
pipe as well.

### Stopping a program to look at it

In [the VS Code extension](editor/vscode), open a `.code` file, click left of a
line number to put a breakpoint there, and press F5. The program runs to that
line and stops, with the names seen there and what they hold, the particle the
handler was given, and the `emit`s that led to it. From there it goes on one
statement at a time: over an `emit to this`, or into the handler that answers
it. An `emit` to a module is one step, and shows what was sent and what came
back.

A breakpoint can have a condition, any value a program can write (`n > 10`),
and any value can be asked for while it is stopped. It also stops at the error
that ends a program, and, if you tick it, wherever a handler fails.

The program is interpreted, as `code run` does it. The debugger is
`code-lsp --debug-adapter`, which speaks the Debug Adapter Protocol, so other
editors can use it too.

### Capability metadata

`code handlers` also reports a `modules` array. Source modules expose the
handler contracts already present in their declarations. Native modules expose
only explicit manifest data; a missing field is `null` rather than an inferred
permission or contract:

```json
{
  "name": "net",
  "kind": "native",
  "handlers": ["Config", "Send"],
  "capabilities": {
    "effects": ["network"],
    "configuration": {"handler": "Config", "fields": null},
    "timeouts": {"Send": 5000},
    "handler_contracts": []
  }
}
```

A module manifest may add versioned `capabilities` metadata:

```json
{
  "capabilities": {
    "schema_version": 1,
    "effects": ["network"],
    "configuration": {"handler": "Config", "fields": []},
    "timeouts": {"Send": 5000},
    "handler_contracts": [
      {
        "name": "Send",
        "fields": [{"wire_name": "url", "type": "String"}],
        "result_class": "Response",
        "result_fields": [{"wire_name": "status", "type": "Number"}]
      }
    ]
  }
}
```

Installation copies this object and the manifest's explicit handler names into
`.code/lock.json`, so catalog output remains available offline. Unsupported
capability schema versions and malformed metadata fail the catalog command;
older manifests without the optional object remain valid. Effects, timeouts,
and native contracts are never guessed from a library's symbols or prose.

`handler_contracts` is what `code check` holds emits to the module to, so it
lists every handler and every field one reads. A `type` is written as a label
is in the language (`Array of String`, `String ∪ Number`), and so is a
`result_class` that is one of several. A handler that takes fields of any name
says `"other_fields": true`, and a module that takes classes of any name (it
carries them somewhere else) says `"other_classes": true` beside
`handler_contracts`. A handler whose answer is not the module's own leaves
`result_class` out. An `Exception` is every handler's to answer and is not
written down.

### A name is a module

A module has state — its settings, its connection — so linking one is not
attaching a piece of code, it is bringing something into being. Two names are
therefore two of them:

```
link "jwt.so" as issuer
link "jwt.so" as verifier

emit Config { secret = "one" } to issuer  get _
emit Config { secret = "two" } to verifier get _
```

Two modules, two secrets, neither aware of the other. An application
wanting two databases writes two links and gets two.

And a name is only ever one module: linking another under a name already
taken is refused before the program starts.

Both halves of that were wrong until 2026-09-04, and neither said so. A
repeated name silently replaced the earlier link, so particles went to
whichever won and answered null for every class the other one handled. And
linking one file twice gave two names for a single module — it looked like
two and behaved like one, so configuring the second changed what the first
had already been set up to do.

Under the hood each link is loaded from its own in-memory image of the same
file: the file on disk stays the single copy, nothing is written anywhere,
and there is no limit beyond ordinary memory. On a system without that
facility the older behaviour remains — one instance, shared — so a second
link is a second name rather than a second module.

A native module may also export **variables** (constants), read as ordinary
fields on the alias. They are deep-copied into the host at `link` time, so
`m.answer` is a plain value rather than a live reference into the module:

```
link "native_modules/test_math.so" as m
assert m.answer = 42
assert m.factors = [2, 3, 5]
```

A `.so` works in **both** output modes — the compiled binary `dlopen`s the
very same library the interpreter does. A `.a` static archive is
`code build` only, since there is no `dlopen` for an archive; those fixtures
are named `buildonly_*`.

**On wasm, `.a` is the only kind there is**, and that is what puts a whole
application in one file. `--target wasm` links the program, the runtime and
every `.a` it linked into a single module, with nothing left to load. A `.so`
is refused, because opening a library while the program runs is not something
wasm can do — the only way to reach a second wasm module is for the host to
instantiate it and wire the two together, which is the host's business and
not a `link`.

**A module can be built for both**, and `console` is the one that is:
`crate-type` stays `cdylib` for the `.so`, and the wasm archive is asked for
on the command line, because a `cdylib` for wasm32 is a whole module of its
own and fails on the very imports an archive is supposed to leave open:

```bash
cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
```

Two things differ inside such a module, both by `cfg`: where its output
goes, and the names of its entry points — unprefixed for a `.so`, prefixed
for a `.a`. `console` prints to stdout on a machine and through one
imported function in a browser, and an application prints without knowing
which. A second module called `console` would have made every program
choose.

**Build a `code-native` module for wasm with LTO on.** Measured on one small
application, the same source each time:

| the app's module | `.wasm` | gzipped |
|---|---|---|
| hand-written, `no_std` | 50 KB | 24 KB |
| `console` on `code-native` | 1.66 MB | 370 KB |
| the same, `CARGO_PROFILE_RELEASE_LTO=fat` and `OPT_LEVEL=z` | 245 KB | 88 KB |

Without LTO the archive's standard library comes along whole; `--gc-sections`
at link time does *not* help, which was measured rather than assumed. A
module that needs nothing from `std` should say `#![no_std]` and costs
almost nothing at all.

**Rust modules link too, and `no_std` ones cost nothing.** Measured on the
same one-line module, built three ways and run under Node:

| module | `.wasm` | gzipped |
|---|---|---|
| C | 25.2 KB | 12.4 KB |
| Rust, `no_std` | 24.7 KB | 12.3 KB |
| Rust, with `std` | 99.3 KB | 33.8 KB |

Rust's standard library and the freestanding runtime coexist in one module
without colliding — the worry that they would not is simply wrong. What
`std` costs is size: about 75 KB, and **once**, not per module, since the
second Rust module linked reuses what the first pulled in. A module that
needs nothing from `std` should still say `#![no_std]`, at which point Rust
is no heavier than C.

A module built for wasm is compiled for `wasm32-unknown-unknown` and must
**not** include `src/wasm_shim.h`: that is the runtime's own private libc and
it defines `memset`, so a module that includes it defines a second one and
the link fails on the duplicate. Leave those undefined and the runtime in the
same module answers them. Discovering the module's prefix needs a symbol
reader that understands wasm objects — the system `nm` reads a native `.a`
and not this one, so `llvm-nm` is tried after it.

A native module does not have to be written in another language. `code build
--target shared` (or `static`) builds a `.code` file *as* one: its handlers
become `code_module_dispatch`,
and another program links the result exactly as it links a C or Rust module.

```
code build greet.code --target shared     # -> build/libgreet.so
```

```code
link "libgreet.so" as g
emit Greet { who = "ada" } to g get r
```

Asking for the container is asking for the library — there is no separate
flag. Its names stay its own, the same rule a source `link` follows, so the
library reports no values at all and the alias is the same empty object.

### Native modules by name

`link "math" as math` names the module, not a file. If there is a `math.code`
it is that, compiled with the program as always. Otherwise it is the native
module `math`, and **the kind of build decides which of its files is meant**:

| Build | `link "math"` is |
|---|---|
| `code build` (an executable), and the program `code run` builds | `math-linux-x86_64.a`, linked into the program |
| `code build --target shared` (a library a host holds) | `math-linux-x86_64.so`, opened beside it, so the host's copy is shared |
| `code run --interpret` | `math-linux-x86_64.so` (the interpreter cannot link an archive in) |
| `code build --target wasm` | `math-wasm32.a`, the browser half |
| `code build --link dynamic` / `--link static` (or `CODE_LINK`) | that, for any native build |

Each name is looked for where a written path is: next to the program, then
the project's `.code/modules/` (through its lock), `$CODE_MODULE_PATH`, and
`~/.code/modules/`. A build that wants the archive and finds only the `.so`
is an error that says so, **never a quiet dynamic link**: releases before
native archives existed carry only the `.so`, so `code install` a newer one
or build with `--link dynamic`. A written `"math.so"` or `"math.a"` is not a
name and is exactly what it says.

An executable built this way needs none of its modules' `.so` files to run.
Two names for one linked-in module are still two modules when it offers an
instance per link, and one shared module when it keeps no state; one that
keeps state and offers neither is refused under a second name.

### Linking while the program runs

`link` inside a handler body opens a module the program only worked out
while running. The path is an expression rather than a quoted literal, and
the name it binds is an ordinary variable holding an **address** rather than
a compile-time alias — so it can be kept, passed around, and stored:

```
Start { path } =>
    link path as app              | the path is a value
    emit Ping { who = "ada" } to app get r
    unlink app                    | and it can be closed again
    return r
```

This is how one program holds another. Build an application with `--target
shared`, and a host can start it, talk to it, and stop it — without the
application knowing it is a guest. It is the same source either way: run it
on its own, or hand its `.so` to a host.

`unlink` is what makes stopping mean something. It calls the module's
release point ([`code_abi.h`](src/code_abi.h) item 9) and unloads it, so a
`.code` guest gives back every block it owned. A guest still linked when the
program ends is released the same way, as part of the same sweep that
releases everything else.

**It refuses while anything the module holds is still working.** Unmapping
code a thread is running in is not a risk to weigh, it is a crash — so
`unlink` asks first, and the question is the same one that keeps a program
alive past its last statement, asked of a held application rather than of an
module. Its answer is an observation, not a promise: a door turns its own
to no as the *last act* of its accepting thread, after that loop has exited.

A refusal, not a silent skip. Told nothing, a host would mark something
stopped that is still answering on its own port.

Only the application knows what it opened, so a host that wants it gone tells
*it* and lets it close its own modules. And stopping a door is not
instantaneous — `Stop` asks, and the thread finishes shortly after — so a
host expecting to unload asks again rather than assuming.

Four things are worth knowing before reaching for it:

- **Modules only.** A `.code` source would mean adding handlers while the
  program runs, and a `.a` is already part of the binary. Only a `.so`.
- **The path is a path**, taken as written and relative to the working
  directory. A top-level `link` is resolved against the *file* that says it,
  which cannot work here: the path does not exist until the program runs, and
  a compiled binary carries no source tree to resolve against.
- **Two links are two modules**, even of the same file — see [A name is
  a module](#a-name-is-an-module). So each has its own address, and
  stopping one leaves the other running.
- **A module that speaks first is heard.** Its queue joins the same list
  a top-level `link` adds to, and leaves it again on `unlink` — so a door
  opened while the program runs is drained by the same loop, and holds the
  program open the same way. This was refused until 1.7.1, when choosing a
  door at runtime became the point.

Everything that can go wrong here is a value, not the end of the program — a
missing file, a stale address, the wrong type of value. A program that opens
modules it worked out at runtime has to survive the ones it cannot open.

**A guest owns its modules, unless the host says otherwise.** By default a
hosted application opens its own — its own file, its own settings, isolated,
exactly as it would running alone. Two applications wanting two databases get
two, and neither can reach the other's.

And it hears them. A module may speak without being asked, into a queue
that a *program's* loop empties; a guest is a library whose stream ran once
and returned, so nothing of its own ever would. Its pushes wake the host
instead, and the host's own drain hands each guest its turn. One loop, no
polling, and nothing at all while everyone is idle.

**A host that wants a say takes it by answering.** Define an `Offer` handler
and the host decides what a guest gets — the host's own copy, a stand-in, or
nothing. Write no such handler and the host furnishes nothing, which is how a
host stays out of an application's business without saying so.

The one thing a host has to answer for is the guest's **door**, because that
is the one module an application cannot own and still be held: a door has
a thread, a thread that outlives the application cannot be unloaded, and an
application that cannot be unloaded never gives its memory back. So an
application built to be held names [`membrane`](crates/modules/membrane) where
it would have named `net_server` — the same particles, the same genes, one
word in its manifest — and its host stands behind that name.

The host answers in its own handlers. A guest's `link` arrives as
`Offer { app, name }`, and each `emit` to what it was given arrives as
`Module { app, name, particle }`:

```
Offer { app, name } =>
    if name = "net_server",  return Offered { }
    return Denied { }

Module { app, name, particle } =>
    if particle._class = "Listen",  return ListenResult { ok = true, port = 0 }
    emit particle to net get answer
    return answer
```

`app` says which guest is asking, so one may be offered what another is
denied. A module the host does not offer is not a failed `link` — it is an
module that refuses: the guest links it and gets an `Exception` on first
use, the way it would from a network that is not there. A host is never ended
by its own policy.

**A page answers the same two questions.** There is no dlopen in a browser
and no process to be one of, so what a shell holds there is a `.wasm` it
fetched and a container it drew it into — but `Offer` and `Module` are the
same words, `app` is the same name, and an application is built once and
runs either way. The module that does it is
[`guest`](crates/modules/guest/README.md); what differs, and why, is written
down there.

#### Linked

The one thing an application can ask about its own situation, and it is not
a question about hosting: **am I a module somebody linked, or am I the
program?**

```
emit Linked to core get me

if me.value
    link "membrane.so" as door        | a module: my linker stands behind it
if not me.value
    link "net_server.so" as door      | the program: open the port
```

One source, one binary each way, both lives — `link` inside an `if` is what
makes it a choice, since the answer is an ordinary value.

**Answered from the build, not from anything at runtime.** A `--target
shared` build is the only thing a linker reaches into, and it says so in its
own start-up, before its first statement. Nothing has to be installed, nobody
has to tell it, and no state is kept. `code run` always says no: an
interpreted run is a program.

**Ask it when the answer changes what is correct**, which is a short list. A
module that leaves a thread running past its release point can never be
unloaded, so a door of your own is the usual reason. Ending the process and
reading command-line arguments are the same kind of thing — right for a
program, wrong for a part of one.

**It deliberately does not say whether anyone is standing behind you.** That
is not this layer's question. A module finds that out by asking the thing
that would need an answer: [`membrane`](crates/modules/membrane) tells a
program plainly when no host is there.

### A module may never end the program

This is the hard rule modules are held to. Whatever goes wrong inside one —
bad input, a failed request, a bug in the module itself — the answer is an
`Exception` handed back to the program (see [Errors](#errors)), never an
exit. A class the module does not handle is null, not a complaint; a field
the particle does not carry is null, so there is nothing for a module to
refuse an emit over.

For a Rust module the rule is *enforced*, not merely asked for: `code-native`
wraps every dispatch in a catch, so even a panic — an `unwrap` on `None`, an
index past the end — comes back as an `Exception` and the program keeps
running. For a C module it is policy only, because a forgotten NULL check
segfaults and an integer `100 / 0` raises SIGFPE, and nothing can catch
either. Rust is therefore the recommended path for anything published; C
remains the ABI's reference implementation.

A module can also **speak first**. If it exports `code_module_set_inbound`,
the host hands it a queue at link time and it may push particles the program
never asked for — which is what an event loop is made of. Those go to the
program's own handlers, not back into the module:

```
link "native_modules/events.so" as ev

Tick { value } =>
    ...

emit Start { value = 3 } to ev get started   | module queues three Ticks
| by here they have all been handled
```

Queued particles are dispatched after each top-level statement — and after
each *loop iteration*, which is a statement boundary too — in the order
pushed. **The handler's return value goes back to the module that pushed**,
so a module can ask a question rather than only announce something:

```
link "http_server.so" as srv

Request { method, path } =>
    return Response { status = 200, body = "hi from $path" }

emit Config { port = 8080 } to srv get _
emit Listen { } to srv get l
```

Nothing new is written on this side — a pushed particle is answered exactly
as any other, by returning one. A module that wants the answer exports
`code_module_inbound_reply`; most do not, and hear nothing. **A pushed class the program has no handler for is dropped**, not an
error: the module chose to speak, so a message nobody asked to hear is not a
mistake by the program. That is what lets a module report a problem without
every program that links it having to care — `http_client` pushes `Exception` and
`Log`. The fixture
[`inbound_unhandled_dropped.code`](tests/inbound_unhandled_dropped.code)
checks that an unhandled pushed particle is dropped and the program continues.
Since 2026-08-28 the outbound direction gives the same answer — `emit` with no
matching handler is null — so the two agree rather than contrast. The cost, accepted deliberately: a module pushing a
*mistyped* class now goes unnoticed.

The queue is bounded at 256 per module, dropping the oldest — a module that
outruns the program costs bounded memory.

A module may push from **a thread of its own**, not only from inside a
dispatch call it was asked on: a timer, a socket accept loop, a terminal
reading keys. A program that wants to receive those has to stay up — and it
says so by starting the thing that pushes, not by writing anything to wait
with. Nothing in the program causes the particles; they arrive because
something else is putting them there:

```
link "modules/timer.so" as timer

Tick { value } =>
    ...

emit Start { value = 3 } to timer get started
```

Notice what is *not* there: no keep-alive loop. **A program does not end at
its last statement while a linked module is still expecting to speak.** A
module says so by exporting `code_module_serving` (see
[`code_abi.h`](src/code_abi.h)); while any linked module answers non-zero,
the runtime parks, wakes on a push, dispatches it, and parks again. It is the
rule a JVM follows for a non-daemon thread, and it costs nothing while idle —
the wait ends on a real push, never on a guessed interval. `http_server`'s
`Stop { }` is how a program of that shape shuts itself down: it ends the
accept thread, nothing holds the program open any more, and `main` finishes.

A module that exports nothing there holds nothing open, so a script that
links `console` and prints a line still ends exactly where it always did.

**Waiting is still the module's job, never the runtime's.** The runtime blocks
on its own queue, which is exact; it never sleeps on your behalf or guesses
how long you meant to wait. A module that is an event source blocks inside its
own `code_module_dispatch` (a condvar, a `recv`, an `epoll`) and returns when
it has something — `http_client` does this for an HTTP round trip.

**A module cannot simply not return, though.** Making `Listen` join its own
accept thread — the obvious way to keep a program alive — parks it one frame
*below* the handler that would answer: the request reaches the queue, the
drain never runs, and the connection times out. Measured, not assumed. A
pushed particle is dispatched between the program's own statements, so a
blocking module has to *return* and let the host do the waiting.

Two things such a module owes its callers. **Bound the block** — a timeout
field, as `http_client` has: nothing in the ABI can stop a module that blocks
forever inside a dispatch. **Expect a backlog** — while one module is parked,
another's pushes queue up behind it, and past 256 the oldest are dropped.

A bare `loop` still works and still means what it always did, for a program
that wants to drive its own iterations. It also still spins a core, exactly
as `loop {}` does in Rust.

The drain stops at a handler's edge. A loop inside a handler does not drain,
because handing a particle over while a handler is running is re-entry, and
[handlers may not re-enter](#handlers).

### Common particles

A module that pushes cannot know who will receive it, and a program's
handler should be its own definition rather than something shaped by which
modules happen to be linked. So the agreement has to live in the particle,
and two of them are common vocabulary:

```
Log       { source, level, message }    | level: Info | Warn | Error | Debug
Exception { source, message, innerException }
```

`Exception` is the same particle a failed frame returns (see
[Errors](#errors)) — pushing one and returning one are the same vocabulary,
reached two different ways. `Log` has no returned counterpart: it exists only
to be pushed.

`source` is the module's own name, and it is the module's *data* — not
something the host adds. It exists so one handler can serve every module
without naming any of them:

```code
Log { source, level, message } =>
    emit Print { value = "[$source] $message" } to term
```

That handler works for `http_client` today and for a module written next year, with
no branching and nothing to update when a link is added.

**Extension is additive.** A module may carry extra fields — a handler that
doesn't list them simply never sees them. What breaks the agreement is
*renaming* the common ones.

**If your shape is not the common one, your name should not be either.** A
module with its own kind of record gives it its own class name
(`NetTrace`, not a private `Log`), and a program handles it separately or
not at all — an unhandled push is dropped, so a module's own vocabulary
costs nothing to a program that isn't interested.

This is a convention, not a mechanism. Nothing enforces it, exactly as
nothing enforces `_class` itself. Two modules that both send `Log` with
different shapes will silently mismatch — the second one's fields arrive as
null — which is a bug in the module that ignored the vocabulary, not a
question the language answers. `http_client` is the reference: see
[`crates/modules/http_client`](crates/modules/http_client/README.md).

### Writing one

[`templates/module/`](templates/module) is a working module — a handler, its
fixture, and the CI workflow that publishes it. Copy it, rename `greet`,
replace the handler. `tests/module_template.rs` builds it and runs its
fixture through both output modes on every CI run, so it cannot quietly stop
working against the ABI it is written for.

**A module is GPL-3.0, and that is not a free choice**: every native module
embeds this project's `runtime.c` — that is how the ABI's value-lifetime
contract works — so it is a derivative work. Fine for most people, but worth
knowing before writing one rather than after.

Publishing needs nothing central: tag the repo, CI attaches the artifact and
its `module.json` to a GitHub Release, and a consumer runs `code install
<url>`. See the [template's README](templates/module/README.md) for the whole
flow and for what to keep when you replace the handler — `guarded`, null for
a class you do not handle, and failures returned as values are the three
rules that make a module unable to break someone else's program.

First-party modules today: `console` (print one line to wherever this
program's output goes — stdout on a machine, the page's console in a
browser), `canvas` (bounded 2D command frames and pointer coordinates in a
browser — see [its README](crates/modules/canvas/README.md)), `dom` (a page
drawn from a value: a tree of tags, attributes and
text, with its stylesheet in the same particle and nothing else in either —
see [its README](crates/modules/dom/README.md)), `guest` (one application
running inside another in a browser — the same two questions a machine host
answers, where there is no dlopen and a container stands in for a process;
see [its README](crates/modules/guest/README.md)),
`math` (numeric utilities — see [its README](crates/modules/math/README.md)),
`arrays` (array utilities — see [its README](crates/modules/arrays/README.md)),
`strings` (text utilities — see [its README](crates/modules/strings/README.md)),
`time` (stateless clock queries, separate from timer — see
[its README](crates/modules/time/README.md)),
`env` (the environment, so a port or a secret comes from the deployment
rather than the source — see [its README](crates/modules/env/README.md)),
`json` (parse JSON text, or pretty-print it — the two things string
interpolation's compact rendering can't do; see
[its README](crates/modules/json/README.md)), `crypto` (bcrypt password
hashing and verification, and random codes — see
[its README](crates/modules/crypto/README.md)), `uuid` (time-ordered
version-7 UUIDs, and reading one back — see
[its README](crates/modules/uuid/README.md)), `jwt` (sign and verify
HS256 JSON Web Tokens — see [its README](crates/modules/jwt/README.md)),
`markdown` (CommonMark + GFM to HTML, with a table of contents and a
split-by-heading — see [its README](crates/modules/markdown/README.md)),
`xml` (XML text, such as an RSS or Atom feed, into a tree of elements — see
[its README](crates/modules/xml/README.md)), `regex` (match, find, replace
and split by pattern, in linear time — see
[its README](crates/modules/regex/README.md)), `csv` (rows of text in and
out — see [its README](crates/modules/csv/README.md)),
`fs` (files and directories under a sandboxed base directory — see
[its README](crates/modules/fs/README.md)), `json_store` (a file-backed
key-value store, one readable JSON file per key — see
[its README](crates/modules/json_store/README.md)), `blob_fs` (blob_storage's
handlers kept as plain files on a disk — see
[its README](crates/modules/blob_fs/README.md)), `vacuole` (an in-process
key→value store with a byte budget that names what it evicts — see
[its README](crates/modules/vacuole/README.md)), `process` (run a command
and capture its output, or spawn and track a child — see
[its README](crates/modules/process/README.md)), `git` (init, clone, commit,
push and status over the system `git`, with a `Config` that checks the
repository's state first — see [its README](crates/modules/git/README.md)),
`mailer` (send email over SMTP, any provider — see
[its README](crates/modules/mailer/README.md)), `azure_mailer` (the same
`Send`, through Azure Communication Services, for when a connection string is
the credential you have — see
[its README](crates/modules/azure_mailer/README.md)), `oauth` (the OAuth 2.0
authorization-code flow for one provider — see
[its README](crates/modules/oauth/README.md)), `mongodb` (documents and a
key/value layer over a MongoDB collection — see
[its README](crates/modules/mongodb/README.md)), `blob_storage` (put, get,
list and delete objects in S3-compatible storage — see
[its README](crates/modules/blob_storage/README.md)), `azure_blob` (the same
put, get, list and delete against Azure Blob Storage, for the one store that
does not speak S3 — see
[its README](crates/modules/azure_blob/README.md)), `media` (the page's
microphone and camera, with the recording arriving as its own particle
because it does not exist when it is asked for — see
[its README](crates/modules/media/README.md)), `cloud_drive` (Google
Drive: the OAuth flow, quota, upload, download, list, delete — see
[its README](crates/modules/cloud_drive/README.md)), `interpreter` (source
text loaded as a linked program of its own — talked to with particles,
unloaded again; what a base module uses to run rules or plugins a person
wrote into it while it runs — see
[its README](crates/modules/interpreter/README.md)), `mqtt` (a broker's
messages arriving as the particle the program named, and particles
published onto it — the house's sensors and switches, over Mosquitto — and
a will the broker publishes if the program vanishes; see
[its README](crates/modules/mqtt/README.md)), `ntfy` (a push
notification to a phone through an ntfy server — a sensor's battery is low,
a door was left open — see [its README](crates/modules/ntfy/README.md)),
`tty` (the terminal as a screen: keys pushed in as the particle the
program named, rows of styled text drawn out, only what changed — see
[its README](crates/modules/tty/README.md)), `syntax` (code source as
coloured spans, by the language's own lexer, still coloured while it does
not lex — see [its README](crates/modules/syntax/README.md)),
`pty` (a shell on a pseudo-terminal: keys in, its screen out as coloured
spans — an editor's integrated terminal; see
[its README](crates/modules/pty/README.md)),
`localai` (chat
completions and audio transcription over an OpenAI-compatible endpoint — see
[its README](crates/modules/localai/README.md)), `http_client` (the seven HTTP
methods, and `Exception`/`Log` pushed back — see
[its README](crates/modules/http_client/README.md)), `http_server`
(requests pushed in, answered by what a `Request` handler returns — see
[its README](crates/modules/http_server/README.md)), and the `net_server` /
`net_client` pair (a configured destination, then particles sent to it and
their answers back, with no protocol of their own and no policy — authentication
and authorization are a chain of handlers, because that is where a user and
their permissions can be read; see
[`net_server`](crates/modules/net_server/README.md) and
[`net_client`](crates/modules/net_client/README.md)), `searchxng` (bounded
queries against a configured SearXNG endpoint — see
[`crates/modules/searchxng`](crates/modules/searchxng/README.md)), and
`api_registry` (cached search over the public OpenAPI registry — see
[`crates/modules/api_registry`](crates/modules/api_registry/README.md)).
Seven of these ship a `<name>_mock` twin — `mailer_mock`, `oauth_mock`,
`mongodb_mock`, `blob_storage_mock`, `cloud_drive_mock`, `git_mock`,
`localai_mock` — same particles and results, but no SMTP server, no
provider, no database, no object store, no Google, no `git`, no model
server: state lives in memory for the life of the process. Link one in place
of the real module to run an app with zero credentials.
`code install <name>` fetches one into `./.code/modules/`, pinned by sha256
in `./.code/lock.json`; `--global` puts it in `~/.code/modules/` instead. An
installed module is linked by name — `link "console.so" as term` — and the
lockfile maps that to the platform asset it pinned; `link` also resolves
against a fixed chain — the script's own directory, then the nearest
project's `.code/modules/`, then `$CODE_MODULE_PATH`, then `~/.code/modules/`
— so where a module came from is always answerable.

## What the language deliberately does not have

Each of these is a decision, not an omission waiting to be filled:

- **No functions.** Handlers, reached by `emit`, are the only call-like
  construct — and the only unit of reuse. They take a particle and return
  one; there are no parameters lists, no return-type declarations, and no
  way to hold one as a value.
- **No `else`.** Write a second `if`.
- **No `while`.** A bare `loop` with `break` is the unbounded loop.
- **No bare block.** A scope comes with a header — `if`, `loop`, or a
  handler. `{ }` is an object and never a scope, which is what makes every
  brace in a file mean one thing.
- **No shared mutation.** `fish.x = 1` changes the variable `fish`, never a
  value anything else holds: there are no references, so nothing can change
  under you.
- **No core I/O.** Reaching the outside world goes through a module, which
  keeps the runtime itself small and the dependency explicit in the source.
  Printing and standard input are `console`'s (`Print`, `ReadLine`,
  `ReadAll`), a program's arguments `env`'s (`Args`).

Everything currently known to be missing or imperfect is written up, one file
per task, in [`docs/todo/`](docs/todo).

## The two output modes

The interpreter (`code run --interpret`) walks the program; `code build`
compiles through LLVM and links a native binary with the system `cc`. The
rule binding them: **every feature must behave identically in both.**

`code run` uses both (ticket 124). It builds the program into the shared
cache (`code cache`) and starts the build. A warm run validates a record of
the entry, linked sources/modules, locks, compiler identity/version, target
and optimisation tier without loading or parsing the program. Changed or
missing inputs take the full loader/build path.
On Unix the driver execs the program, preserving its PID, environment,
standard streams, exit status and signals; it does not wait beside it.
Other platforms retain spawn-and-wait. A small program is built optimised
before its first run, in tens of
milliseconds. A large one (more than about 500 lines with what it links)
starts on a quick `-O0` build while the optimised one is made in the
background for the runs after. Where nothing can be built — no LLVM in this
`code`, no linker, a program the compiler refuses — `code run` interprets,
so what it says about a broken program is what the interpreter says. Under
the tests `CODE_RUN=interpret` (`.cargo/config.toml`), so `code run` there is
the interpreter the fixtures compare with compiled code.

The Linux release contains two files that must stay together: `code`, the
small launcher without LLVM, and `code-driver`, the full CLI/compiler.
Warm ordinary runs exec directly from the launcher; misses and other CLI
commands delegate to the driver. This avoids the LLVM-linked executable's
startup work even on a cache hit. From a workspace source build, use
`target/release/code-launcher` beside `target/release/code` for this layout;
the latter remains the standalone full CLI for existing tools and embedders.
No interpreter or language semantics depend on the launcher.

That is enforced, not aspirational. [`tests/run_language_tests.rs`](tests/run_language_tests.rs)
discovers every `tests/*.code` file and runs it through both paths:

- a plain `foo.code` must succeed in both, and the compiled binary must leak
  nothing — it runs with `CODE_CHECK_LEAKS=1`, so the runtime aborts at exit
  if any heap block survives;
- a `fail_foo.code` must fail in both, whether at compile time or at run
  time;
- a `buildonly_foo.code` is the one sanctioned exception — a `.a`-linked
  module, which must fail under `code run` and succeed under `code build`.

The fixtures are the specification. Each asserts its own expected values, so
"what does this construct do" is answered by an executable file rather than
by prose that can drift.

The invariant is written as *behaviour*, but since 2026-08-28 the two modes
agree on their error **text** as well, down to the line, column and caret —
[`tests/message_parity.rs`](tests/message_parity.rs) runs failing programs
through both and compares the whole report. That is not politeness: a failed
frame returns an `Exception` whose `message` the program can read (see
[Errors](#errors)), so two backends wording a failure differently would be a
difference in what a program *computes*.

## Tests

`code test` runs every `*.code` file under `./tests`, interpreted and built, and reports it.
There is nothing to declare and no framework to learn: a fixture passes by
running to the end, and a fixture whose file name starts with `fail_` passes
by *not* getting there.

```
$ code test
ok    tests/loops.code
ok    tests/fail_type_mismatch.code
FAIL  tests/handlers.code
      interpreted:
        error: assertion failed
         --> tests/handlers.code:12:1
          |
       12 | assert reply.text = "hi"
          | ^
      compiled:
        error: assertion failed
         --> tests/handlers.code:12:1
          |
       12 | assert reply.text = "hi"
          | ^

2 passed, 1 failed
```

That is the same convention this repository's own suite runs on, and it works
because `assert` is already the language's way of saying what should hold — a
test is just a program, so a runner only has to say which programs stopped.

Each fixture runs twice: interpreted, and built and run with
`CODE_CHECK_LEAKS` on. It passes only when both runs do what its name says,
so a difference between the two modes, or a built program that ends still
owning memory, fails the test even when every `assert` holds.

A path may be a directory (walked for `*.code`) or a single fixture. `link`
resolves relative to the file doing the linking, so a fixture under `tests/`
reaches a module or another source file by its own relative path, wherever
you run from.

## One canonical layout

`code format` gives `.code` source a single layout the way `cargo fmt` does
for the Rust half of this repo, and the same CI step enforces it. Editors get
it through [`crates/code-lsp`](crates/code-lsp), which serves the identical
function over `textDocument/formatting`.

It formats the **token stream**, never the AST — which is not an
implementation detail but the reason it is safe to run on your files. The AST
is desugared by design: comments are gone by the time it exists, `n += 1` has
become `n = n + 1`, `Timestamp {}` has become an object literal, and `1.50`
has become an `f64`. A formatter built on it would silently rewrite all four.
Working from tokens, every piece of output is a slice of the input, so
literals keep their spelling and comments survive verbatim.

Hard line breaks stay yours. There is no maximum width and no re-flow: a
`{ x = 1 }` written inline stays inline, and a multi-line array stays
multi-line. What gets normalized is indentation, spacing between tokens, and
runs of blank lines.

Three properties are checked over every fixture in
[`tests/`](tests), in [`tests/format_fixtures.rs`](tests/format_fixtures.rs):
the token stream is identical before and after (so the meaning cannot have
changed), every comment survives in order, and formatting twice is the same
as formatting once.

A file that does not parse is reported and left alone, never half-rewritten.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and propose a change.
Questions, and things made with Code, are welcome in
[Discussions](https://github.com/codelovesme/code/discussions). Report a
vulnerability [privately](SECURITY.md).

## Repository layout

```
src/            the language: lexer, parser, ast, interpreter, codegen (LLVM),
                loader (modules), native (dlopen), runtime.c + code_abi.h
tests/          *.code fixtures (the spec) + the harnesses that run them
crates/
  code-wasm/    interpreter-only build for the browser playground (npm)
  code-native/  the crate for writing native modules in Rust (crates.io)
  code-lsp/     diagnostics, completion, hover, navigation, rename, outline,
                semantic tokens and formatting, over the real
                lexer/parser and the same `code format` the CLI runs; and
                the debugger, over the interpreter
  modules/      first-party modules: console, canvas, dom, guest, math, strings, arrays, time, env, json,
                json_store, vacuole, crypto, uuid, jwt, markdown, xml, regex, csv, fs, process, git, mailer,
                azure_mailer,
                oauth, mongodb, blob_storage, azure_blob, blob_fs, cloud_drive, localai,
                searchxng, api_registry, media, clipboard, interpreter, mqtt, ntfy, tty, syntax, pty,
                http_client, http_server, net_client, net_server — plus
                <name>_mock twins for
                mailer, oauth, mongodb, blob_storage, cloud_drive, git, localai
editor/         the Visual Studio Code extension, a tree-sitter grammar, and
                setup for Neovim, Helix and Zed
site/           the playground; build.py embeds tests/*.code as examples
templates/      module/ — a working starting point for publishing your own
docs/todo/      open tasks, one file each, written to be picked up cold
```

`src/ast.rs` carries the design decisions and their reasons per construct;
`src/runtime.c`'s header comments cover the compiled value model and its
refcounting rules.

## License

GPL-3.0. See [LICENSE](LICENSE).
