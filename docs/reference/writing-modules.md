# Writing a module

## A module may never end the program

This is the hard rule modules are held to. Whatever goes wrong inside one —
bad input, a failed request, a bug in the module itself — the answer is an
`Exception` handed back to the program (see [Errors](errors.md)), never an
exit. For a class it does not handle the module answers null, and the program
gets an `Exception` that says so; a handler that did its work always answers a
particle. A field the particle does not carry is null, and a field sent as null
is the same as one left out: in Rust, `given_field` reads an optional field that
way, and `find_field` is for one where null is a value of its own.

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
link "timer" as timer

heard = 0
Tick { value ∈ Number } =>
    heard += value
    return Heard

send Delay { ms = 5, then = Tick { value = 3 } } to timer get started
```

Queued particles are dispatched after each top-level statement — and after
each *loop iteration*, which is a statement boundary too — in the order
pushed. An event the program [emits](particles.md#emit) waits for the same
moment and is heard after them. Where several files handle the class, each hears
what is pushed. **The handler's return value goes back to the module that pushed**,
so a module can ask a question rather than only announce something:

```code waits
link "http_server" as srv

Request { method ∈ String, path ∈ String, … } =>
    return Response { status = 200, body = "hi from $path" }

send Config { port = 8080 } to srv
send Listen { } to srv get l
```

Nothing new is written on this side — a pushed particle is answered exactly
as any other, by returning one. A module that wants the answer exports
`code_module_inbound_reply`; most do not, and hear nothing. Export it only to do
something with the answer: a failure is then the module's to deal with, and the
program does not hear of it.

A module adds nothing of its own bookkeeping to a particle: a handler's
fields are closed, and what it did not ask for would be refused. A module that
has to know *which* push is being answered, such as a server with several
callers waiting, pushes with a number beside the particle
(`emit_inbound_to(number, &particle)`) and hears the answer with that number
(`declare_inbound_reply_to!`, `code_abi.h` item 15). The program never sees
it.

**What a module says later goes to the file that asked.** A program's files
share one module, and a timer that one of them set rings for that one. In Rust,
start a thread that pushes with `code_native::spawn`, in place of `std::thread`'s:
what it pushes lands with the file whose `send` was being answered when it
started. In C, `code_module_set_inbound` is called again when another file asks,
with a queue for that one: keep what it was last given along with the work. Where
the asking file has no handler for the class, every file that has one hears it.

**What a module takes, it hears.** A program's `emit` reaches every module it
links at the top level whose [contract](#capability-metadata) has a
handler of that class. It arrives like anything sent, and what the module
answers is dropped, but for an `Exception`, which goes to the program's own
handler.

**A pushed class the program has no handler for is dropped**, not an
error: the module chose to speak, so a message nobody asked to hear is not a
mistake by the program. That is what lets a module report a problem without
every program that links it having to care — `http_client` pushes `Exception` and
`Log`. The fixture
[`inbound_unhandled_dropped.code`](../../tests/inbound_unhandled_dropped.code)
checks that an unhandled pushed particle is dropped and the program continues.
The module that asked for the answer hears null. The cost, accepted
deliberately: a module pushing a *mistyped* class goes unnoticed.

**A pushed particle whose handler fails goes to the program's
`Exception … =>`**, with one the handler does not take: `handler 'Tick' takes no
field 'id'`. Nobody else would hear of it, unless the module asked for the answer
(`code_module_inbound_reply`, `declare_inbound_reply_to!`); then the module gets it. An event of the page's is
the same. The program goes on.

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

`Exception` is the same particle a failed handler answers (see
[Errors](errors.md)). One that is pushed goes straight to the program's
`Exception … =>`, where a returned one that nobody took ends up too. `Log` has no returned counterpart: it exists only
to be pushed.

`source` is the module's own name, and it is the module's *data* — not
something the host adds. It exists so one handler can serve every module
without naming any of them:

```code
link "console" as term

Log { source ∈ String, level ∈ String, message ∈ String } =>
    send Print { value = "[$source] $message" } to term
    return Noted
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

What a module takes and answers is in the `capabilities` of its manifest:

```json
{
  "capabilities": {
    "schema_version": 2,
    "effects": ["network"],
    "configuration": {"handler": "Config", "fields": []},
    "timeouts": {"Send": 5000},
    "handler_contracts": [
      {
        "name": "Send",
        "comment": "Posts to one address, and waits for it.",
        "fields": [{"wire_name": "url", "type": "String"}],
        "answers": [
          {
            "name": "Response",
            "fields": [
              {"wire_name": "status", "type": "Number"},
              {"wire_name": "body", "type": "String ∪ Null"}
            ]
          },
          {"name": "Moved", "fields": [{"wire_name": "to_url", "type": "String"}]}
        ]
      }
    ]
  }
}
```

`handler_contracts` is the module's contract, and a program that links a module
without one is refused (`no-contract`): nothing it sends could be checked, nor
what comes back. It lists every handler, with

- `comment`, which may be left out: what the handler is for;
- `fields`: every field the handler reads. A `type` is written as a label is in
  the language (`Array of String`, `String ∪ Number`), and a field may be left
  out exactly when its type takes null;
- `answers`: each class it answers, with that class's own fields. An
  `Exception` is every handler's to answer and is not written down.

What it cannot list it says instead. A handler that takes fields of any name
has `"other_fields": true`, and so has an answer with fields of any name. A
handler that hands on what somebody else answered has `"other_answers": true`,
beside `answers` or in its place. A module that takes classes of any name (it
carries them somewhere else) has `"other_classes": true` beside
`handler_contracts`.

`code check` holds what a program sends to the contract, and follows its answers.
The module itself is held to it as it runs: an answer of another class, without
a field it promised, with a value of another type or with a field the contract
does not have never reaches the program. The sender gets an `Exception` that
says which:

```text
'Send' of module 'post' says it answers 'status' ∈ Number, and did not
```

`code build --target shared` and `--target static` write the manifest of a
module written in Code beside the library, `greet.json` for `greet.so`, from
its headings, the comments above them and what its handlers return. Such a manifest has two entries more:

- `emits`: the classes it [emits to its base](modules.md#to-who-links-this-file);
- `links`, for a `.so`: the name of each of its links and the classes it sends
  there. This is what may be [given to it](modules.md#what-a-linked-files-links-are-of).

The library side of both is `code_abi.h` items 17 and 18, which a module written
by hand may leave out.

Installation copies the contract and the manifest's explicit handler names into
`.code/lock.json`, so catalog output remains available offline. A contract of
another `schema_version` was written for another version of Code and is not
read. `effects`, `timeouts` and `configuration` may be left out, and nothing is
guessed from a library's symbols or prose.
