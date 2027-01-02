# Linking while the program runs

`link` inside a handler body opens a module the program only worked out
while running. The path is an expression rather than a quoted literal, and
the name it binds is an ordinary variable holding an **address** rather than
a compile-time alias — so it can be kept, passed around, and stored:

```code
Start { path ∈ String } =>
    link path as app              | the path is a value
    send Ping { who = "ada" } to app get r
    unlink app                    | and it can be closed again
    return r
```

This is how one program holds another. Build an application with `--target
shared`, and a host can start it, talk to it, and stop it — without the
application knowing it is a guest. It is the same source either way: run it
on its own, or hand its `.so` to a host.

`unlink` is what makes stopping mean something. It calls the module's
release point ([`code_abi.h`](../../src/code_abi.h) item 9) and unloads it, so a
`.code` guest gives back every block it owned. A guest still linked when the
program ends is released the same way, as part of the same sweep that
releases everything else.

**It refuses while anything the module holds is still working.** Unmapping
code a thread is running in is not a risk to weigh, it is a crash — so
`unlink` asks first, and the question is the same one that keeps a program
alive past its last statement, asked of a held application rather than of a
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
- **One file is one module**, here as at the top level: a second `link` of a
  file that is open is of the same one, and the last `unlink` closes it. `link
  new path as app` opens another, with its own address, and stopping one leaves
  the other running. What the program links at its top level is not among them:
  that may be built into it.
- **A module that speaks first is heard.** Its queue joins the same list
  a top-level `link` adds to, and leaves it again on `unlink` — so a door
  opened while the program runs is drained by the same loop, and holds the
  program open the same way. This was refused until 1.7.1, when choosing a
  door at runtime became the point.

An [event](particles.md#emit) reaches such a module only by name, `emit … to
app`, and one still on its way when the module is unlinked is a failure like any
other.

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
application built to be held names [`membrane`](../../crates/modules/membrane) where
it would have named `net_server` — the same particles, the same handlers, one
word where it is linked — and its host stands behind that name.

The host answers in its own handlers. A guest's `link` arrives as
`Offer { app, name }`, and each `send` to what it was given arrives as
`Module { app, name, particle }`:

```code
link "net_server" as net

Offer { app ∈ String, name ∈ String } =>
    if name = "net_server", return Offered
    if name = "fs", return Denied
    return Own

Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    if particle._class = "Listen",  return ListenResult { ok = true, port = 0, message = "" }
    send particle to net get answer
    return answer

send Offer { app = "shop", name = "net_server" } to this get answer
assert answer ∈ Offered
```

`app` says which guest is asking, so one may be offered what another is
denied. What the host answers in a module's place is held to that module's
[contract](types.md#what-is-checked-and-when), as the module's own answers are.
`Own` leaves the guest to open its own, as every guest of a host
without the handler does, and any other answer refuses. A module the host
refuses is not a failed `link` — it is a module that refuses: the guest links it and gets an `Exception` on first
use, the way it would from a network that is not there. A host is never ended
by its own policy.

**A page answers the same two questions.** There is no dlopen in a browser
and no process to be one of, so what a shell holds there is a `.wasm` it
fetched and a container it drew it into — but `Offer` and `Module` are the
same words, `app` is the same name, and an application is built once and
runs either way. The module that does it is
[`guest`](../../crates/modules/guest/README.md); what differs, and why, is written
down there.

## Linked

The one thing an application can ask about its own situation, and it is not
a question about hosting: **am I a module somebody linked, or am I the
program?**

```code
send Linked to core get me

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
unloaded, so a door of your own is the usual reason. Reading command-line
arguments is the same kind of thing — right for a program, wrong for a part of
one. So is ending the process, and core sees to that one itself: `Exit` from a
module is refused ([Exit](particles.md#exit)).

**It deliberately does not say whether anyone is standing behind you.** That
is not this layer's question. A module finds that out by asking the thing
that would need an answer: [`membrane`](../../crates/modules/membrane) tells a
program plainly when no host is there.
