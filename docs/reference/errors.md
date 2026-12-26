# Errors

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

```text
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

**One nobody took is said.** An emit without `get` leaves its answer where it
is, and when that is an `Exception` nobody would know: it is said on stderr, or
on the console of the page, as `warning: main.code:4:5: cannot apply '+' to a
number and a null; nobody took the answer`. So is the failure of a handler that
a module or the page called on its own. `get _` is how a program says it does
not want to know. It is a warning and no more: the program carries on.

```code
link "console.so" as term

Divide { a, b } =>
    return Quotient { value = a / b }

Outer { } =>
    emit Divide { a = 1, b = 0 } to this get r   | r is an Exception
    emit Print { value = "still here" } to term   | and this still runs
    return Report { inner = r }                   | pass it on, or don't

emit Outer to this get report
assert report.inner is Exception
```

Only the frame where the failure happened unwinds — which makes this a
result-returning model rather than exceptions with unwinding, closer to a
`Result` than to try/catch.

**All three emit targets answer the same way.** A handler you wrote, a linked
module, and `core` each return an `Exception` when they cannot do the work.
None of them can end your program; a module in particular is held to that as a
hard rule (see [Modules](modules.md)).

**At the top level there is no frame to return into**, so a failure there ends
the program with a non-zero status — which is what "returned an `Exception`
from the outermost call" amounts to.

```code fails
assert 1 = 2        | error: assertion failed, and the program stops
```

## A field that is not there

A particle without a field and one whose field is null are the same particle to
whoever takes it. A handler's label asks for one that is there (see
[Handlers](handlers.md)); where nothing asks, it reads as null — exactly as
`.field` does everywhere else — and the handler runs and answers on that basis.

## What still ends the program before it starts

Errors found before the first statement runs are refusals, not values: a parse
error, an undefined name, a `link` that cannot be resolved, a duplicate
handler. Both output modes refuse the
same programs, and refusing early is preferred to failing halfway through,
after a program has already had effects.
