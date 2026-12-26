# Writing a module

## A module may never end the program

This is the hard rule modules are held to. Whatever goes wrong inside one —
bad input, a failed request, a bug in the module itself — the answer is an
`Exception` handed back to the program (see [Errors](errors.md)), never an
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

```code
link "timer.so" as timer

heard = 0
Tick { value } =>
    heard += value
    return Heard

emit Delay { ms = 5, then = Tick { value = 3 } } to timer get started
```

Queued particles are dispatched after each top-level statement — and after
each *loop iteration*, which is a statement boundary too — in the order
pushed. **The handler's return value goes back to the module that pushed**,
so a module can ask a question rather than only announce something:

```code waits
link "http_server.so" as srv

Request { method, path, … } =>
    return Response { status = 200, body = "hi from $path" }

emit Config { port = 8080 } to srv get _
emit Listen { } to srv get l
```

Nothing new is written on this side — a pushed particle is answered exactly
as any other, by returning one. A module that wants the answer exports
`code_module_inbound_reply`; most do not, and hear nothing.

A module adds nothing of its own bookkeeping to a particle: a handler's
fields are closed, and what it did not ask for would be refused. A module that
has to know *which* push is being answered, such as a server with several
callers waiting, pushes with a number beside the particle
(`emit_inbound_to(number, &particle)`) and hears the answer with that number
(`declare_inbound_reply_to!`, `code_abi.h` item 15). The program never sees
it.

**A pushed class the program has no handler for is dropped**, not an
error: the module chose to speak, so a message nobody asked to hear is not a
mistake by the program. That is what lets a module report a problem without
every program that links it having to care — `http_client` pushes `Exception` and
`Log`. The fixture
[`inbound_unhandled_dropped.code`](../../tests/inbound_unhandled_dropped.code)
checks that an unhandled pushed particle is dropped and the program continues.
Since 2026-08-28 the outbound direction gives the same answer — `emit` with no
matching handler is null — so the two agree rather than contrast. The cost, accepted deliberately: a module pushing a
*mistyped* class now goes unnoticed.

**A pushed particle the handler does not take is said on stderr.** Nobody asked
for it, so its refusal has no reader: `warning: handler 'Tick' takes no field
'id'; what was sent is lost`. The program goes on. In a page the console says it,
for an event of the page's as well.

The queue is bounded at 256 per module, dropping the oldest — a module that
outruns the program costs bounded memory.

A module may push from **a thread of its own**, not only from inside a
dispatch call it was asked on: a timer, a socket accept loop, a terminal
reading keys. A program that wants to receive those has to stay up — and it
says so by starting the thing that pushes, not by writing anything to wait
with. Nothing in the program causes the particles; they arrive because
something else is putting them there, as the timer above does.

Notice what is *not* there: no keep-alive loop. **A program does not end at
its last statement while a linked module is still expecting to speak.** A
module says so by exporting `code_module_serving` (see
[`code_abi.h`](../../src/code_abi.h)); while any linked module answers non-zero,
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
because handing a particle over there would run one handler in the middle of
another that did not ask for it.

## Common particles

A module that pushes cannot know who will receive it, and a program's
handler should be its own definition rather than something shaped by which
modules happen to be linked. So the agreement has to live in the particle,
and two of them are common vocabulary:

```text
Log       { source, level, message }    | level: Info | Warn | Error | Debug
Exception { source, message }
```

Push them with these fields and no empty ones: a program's handler that names
both would refuse a third. A module may add what its README names, such as
`_request_id` on the outcome of something asked for earlier, so one handler
that hears several modules ends its list with `…`.

`Exception` is the same particle a failed frame returns (see
[Errors](errors.md)) — pushing one and returning one are the same vocabulary,
reached two different ways. `Log` has no returned counterpart: it exists only
to be pushed.

`source` is the module's own name, and it is the module's *data* — not
something the host adds. It exists so one handler can serve every module
without naming any of them:

```code
link "console.so" as term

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
[`crates/modules/http_client`](../../crates/modules/http_client/README.md).

## Writing one

[`templates/module/`](../../templates/module) is a working module — a handler, its
fixture, and the CI workflow that publishes it. Copy it, rename `greet`,
replace the handler. `tests/module_template.rs` builds it and runs its
fixture through both output modes on every CI run, so it cannot quietly stop
working against the ABI it is written for.

**A module you write is yours**, open or closed, under any license. A native one
carries this project's `runtime.c` inside it, so it owes one line of credit: see
the [template's README](../../templates/module/README.md). You may also take a
module of this repository, change it, and publish it as a module for Code under
a name of your own.

Publishing needs nothing central: tag the repo, CI attaches the artifact and
its `module.json` to a GitHub Release, and a consumer runs `code install
<url>`. [Listed in the community index](../../community/README.md), it installs
by name and the site's catalog shows it. See the [template's README](../../templates/module/README.md) for the whole
flow and for what to keep when you replace the handler — `guarded`, null for
a class you do not handle, and failures returned as values are the three
rules that make a module unable to break someone else's program.

## Capability metadata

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
