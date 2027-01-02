# Names and scope

`name = expr` is the whole of it: it assigns the visible binding of that
name, and introduces one in the current scope if there is none.

**Nothing may shadow a name already in scope.** That is what makes one form
enough — the two readings are never both available, so no keyword has to
choose between them and no reader has to work out which happened. That is why there is
no `let`.

**A name starts with a letter or `_`, and goes on with letters, digits and
`_`**, of any alphabet: `değer`, `größe`, `имя`. One that starts with a capital
is a [particle's class](particles.md) or a `type`, `Öğe` as much as `Point`, and
never a variable.

A declaration may carry a type, and so may an object field or a handler's
field list:

```code
port ∈ Number = 8080
request = { url ∈ String = "https://example.com", retries ∈ Number = 3 }

Greet { who ∈ String } =>
    return Greeting { text ∈ String = "hello, $who" }
```

Annotations are [static contracts](types.md#labels), not conversions
or runtime checks. `code check` diagnoses a statically known mismatch such as
`port ∈ Number = "8080"`, and a label holds for as long as its variable does:
`port = "eighty"` ten lines on is one too, and so is a value of another type that
reaches `port` through another variable. `code run` and `code build` refuse it
before anything runs or is written. With `--no-check` that assignment runs and
`port` holds a String. This differs from changing a binding's inferred type
later, which is refused with that flag too (see [Data types](types.md#data-types)).
Use `∈` as an *expression* when you want to test the actual value:

```code
port ∈ Number = 8080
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

Change { email ∈ String as e } =>
    return R { who = e }
```

Without the `as`, that handler is refused before the program runs — by both
output modes, so neither accepts what the other rejects.

## Words of the language

Nothing can be called by one of these but a field:

`and` `as` `assert` `base` `break` `continue` `core` `emit` `false` `get` `if`
`is` `link` `loop` `not` `null` `or` `over` `return` `send` `this` `to` `true`
`unlink`

A field may, since only a name can stand where one does: `mail.to`,
`{ to = "ada" }`, `type Mail = { to ∈ String }`. A handler or a `get` that reads
such a field gives it another name for its body:

```code
Post { to ∈ String as recipient } =>
    return Posted { to = recipient }

send Post { to = "ada" } to this get { to as sent }
assert sent = "ada"
```

`pass`, `type`, `of` and `length` mean something in one place each, and are
ordinary names everywhere else. `length` alone is no variable's name, as it
would have two meanings in an index. So will every word be that is
[added later](versions.md#the-promise).
