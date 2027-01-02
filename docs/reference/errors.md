# Errors

When a statement cannot be done — `10 / 0`, an `assert` that does not hold — the
handler it is in ends there, and what went wrong is its answer: an `Exception`.

```code
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

send Divide { a = 10, b = 0 } to this get r
if r ∈ Exception, assert r.message = "division by zero"
```

Whoever sent it has two ways: ask about it, or let it go up.

## Asking

The lines straight under a `send` that ask what its answer is belong to it. A
question about `Exception` there takes the failure:

```code
Find { id ∈ Number } =>
    if id = 0, return Missing {}
    return Found { half = 100 / (id - 1) }

Show { id ∈ Number } =>
    send Find { id = id } to this get r
    if r ∈ Missing, return Shown { text = "nothing there" }
    if r ∈ Exception, return Shown { text = "went wrong: $r.message" }

    return Shown { text = "half is $r.half" }

send Show { id = 0 } to this get none
assert none.text = "nothing there"

send Show { id = 1 } to this get wrong
assert wrong.text = "went wrong: division by zero"

send Show { id = 3 } to this get found
assert found.text = "half is 50"
```

Any other line ends the group. An `if`, an `assert`, an assignment and a
`return` belong to it when they ask `r ∈ …` or `r ∉ …`.

Only a question that names `Exception` takes a failure. `if r ∉ Quotient, …`
asks which of the handler's answers came back, and a failure goes up past it. To
treat both alike, ask both: `if r ∈ Exception or r ∉ Quotient, …`.

## Going up

With no such question under it, a failure is not an answer. It goes up from the
`send`, as it is, and the lines below do not run:

```code
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

Average { sum ∈ Number, count ∈ Number } =>
    send Divide { a = sum, b = count } to this get r
    return Mean { value = r.value }     | r is a Quotient here, for certain

send Average { sum = 10, count = 0 } to this get mean
assert mean ∈ Exception
if mean ∈ Exception, assert mean.handler = "Divide"
```

Asking about it later is refused, since by then it can no longer be one:

```code fails
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

send Divide { a = 1, b = 0 } to this get r
half = r.value / 2
assert r ∉ Exception
```

It looks for somebody to take it in this order:

1. a question under the `send`,
2. the handler's own `Exception … =>`,
3. whoever sent to that handler, in the same two ways,
4. at the top, the program's `Exception … =>`.

One that nobody takes is lost.

## A handler's own `Exception … =>`

A handler may end with a part that takes whatever went wrong anywhere in it.
What that part returns is the handler's answer:

```code
Divide { a ∈ Number, b ∈ Number } =>
    return Quotient { value = a / b }

Report { sum ∈ Number, count ∈ Number } =>
    title = "Report"
    send Divide { a = sum, b = count } to this get r
    return Page { title = title, text = "mean $r.value" }
    Exception { message ∈ String, … } =>
        return Page { title = title, text = "no mean: $message" }

send Report { sum = 10, count = 0 } to this get page
assert page = Page { title = "Report", text = "no mean: division by zero" }
```

It is the last thing in the handler, there is one of it at most, and it is only
ever for `Exception`. It sees the handler's names; one the handler had not come
to is null. What goes wrong in it, and an `Exception` a handler `return`s, go to
whoever sent it, not round to it again.

## The program's `Exception … =>`

At the top level of a file nobody has sent anything, so what goes wrong there goes to
the program's handler for `Exception`. So does the failure of a handler that a
module or a page sent something to on its own, with nobody waiting for the
answer:

```code fails
link "console" as term

Exception { message ∈ String, at ∈ String ∪ Null, … } =>
    send Print { value = "$message ($at)" } to term
    return Told

half = 1 / 0            | prints: division by zero (main.code:7:1)
emit Print { value = "never printed" } to term
```

The rest of the top level does not run. The program stays up as long as its
modules do: a server goes on answering.

The language writes nothing by itself. Without that handler, a failure at the
top is lost, and the program ends as if nothing had happened. When you test,
you want to hear of it: `code test`, the prompt and the debugger tell you, and
so does any program run with `CODE_TEST=1`, which then ends with a non-zero
status. What was emitted before the failure is heard first:

```code fails
assert 1 = 2        | error: assertion failed
```

A test whose program has an `Exception … =>` has to be able to fail as well.
Under `CODE_TEST` an `assert` that does not hold counts there too, and so does
whatever ends the top level, since the lines under it are not run. A program that
cannot start, for a mistake found before the run or a module that is not there,
always says so.

## What an `Exception` is

```text
Exception { message ∈ String, source ∈ String ∪ Null, at ∈ String ∪ Null, handler ∈ String ∪ Null, innerException, … }
```

- `message` is prose for a person to read. Every failure has one.
- `source` names who could not do the work: `"core"` for the language's own
  failures, the module's name for a module's.
- `at` is the statement that failed, as `"main.code:12:5"` (file, line,
  column), and `handler` the class of the handler it is in. One that says no
  place of its own gets the place of the `send` it went up from, and the
  handler that `send` is in: a module's, one you returned, and one that says
  nobody took what was sent, or that it was not what the handler asks for.
  Where there is no `send`, for an event and for what comes from a module or
  a page, `handler` is the class of what came.
- `innerException` is the failure underneath this one, or null.

It may have more: what you put in one of your own is there for whoever takes
it. `Exception` is a type like one you write, so a label may name it, and it is
one and the same everywhere. One you `return` needs its `message`:

```code fails
Find { id ∈ Number } =>
    return Exception { code = 404 }

send Find { id = 1 } to this
```

and an `Exception … =>` takes every failure there is, so its list ends with `…`
and asks no more of a field than the above says:

```code fails
Exception { message ∈ String } =>
    return Noted
```

**Every target answers the same way.** A handler you wrote, a linked module and
`core` each answer an `Exception` when they cannot do the work, and one sent a
class it does not take is no different: `'Greet' got no answer from this`. None
of them can end your program; a module is held to that as a hard rule (see
[Modules](modules.md)).

## Doing nothing

`pass` is a statement that does nothing, for a body that has to say so. Under an
`send` it takes a failure and goes on:

```code
Save { n ∈ Number } =>
    return Saved { half = 1 / n }

send Save { n = 0 } to this get r
if r ∈ Exception, pass
```

A handler with nothing to do still answers: `Closed {} => return Done`.

## A field that is not there

A particle without a field and one whose field is null are the same particle to
whoever takes it. A handler's label asks for one that is there (see
[Handlers](handlers.md)); where nothing asks, it reads as null, and the handler
runs and answers on that basis. A field that is known never to be there is
[refused before the run](types.md#what-a-handler-answers).

## What still ends the program before it starts

Errors found before the first statement runs are refusals, not values: a parse
error, an undefined name, a `link` that cannot be resolved, a duplicate
handler. Both output modes refuse the
same programs, and refusing early is preferred to failing halfway through,
after a program has already had effects.
