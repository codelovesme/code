# `http_server` — HTTP requests, answered by a handler

The other half of [`http_client`](../http_client). The client asks the world
a question; this lets the world ask one of your program.

```code
link "http_server.so" as srv

Request { method, path, … } =>
    return Response { status = 200, body = "hi from $path" }

emit Config { port = 8080 } to srv get _
emit Listen {} to srv get l
assert l.ok
```

That is the whole program — **there is no keep-alive loop.**

## Handlers

```
Config { port?, host?, max_body_bytes?, response_timeout_seconds? } → ConfigResult { ok }
Listen { }                                                          → ListenResult { ok, port, message }
Stop   { }                                                          → StopResult   { ok }
```

**Configuration and the action are separate.** `Config` sets what the server
binds and serves as; `Listen` binds the socket and starts serving, and takes
no fields. `Config` is optional — `Listen` uses the defaults below if nobody
sends it — but sending `Config` *after* `Listen` is an `Exception`: the
socket is already bound.

| `Config` field | Kind | Default | Meaning |
|---|---|---|---|
| `port` | Number | `0` | 0 asks the OS for a free one; `ListenResult.port` says which. Must be a whole number in `0..=65535` |
| `host` | String | `127.0.0.1` | loopback unless you say otherwise (`"0.0.0.0"` opens it to the network) |
| `max_body_bytes` | Number | `1048576` | a larger request body is refused with 400 |
| `response_timeout_seconds` | Number | `10` | how long a connection waits for the program before answering 504 itself |

A bad value in any `Config` field is an `Exception`, not a silent coercion.
One `Listen` per program: a second one answers `ok: false`.

## How long the program lives

`Listen` starts a thread. While that thread is alive this module answers the
ABI's `code_module_serving`, and **the host keeps the program up for exactly
that long** — the same rule a JVM follows for a non-daemon thread. So the
program runs past `assert l.ok`, reaches the end of its statements, and goes
on serving. Idle it costs nothing: the runtime parks on its own queue and
wakes on a real request, not on a poll interval.

`Stop { }` is how it ends. It stops the accept thread; nothing holds the
program open any more, and `main` finishes on its own:

```code
Request { method, path, … } =>
    if path = "/shutdown"
        emit Stop {} to srv get s
        return Response { status = 200, body = "bye" }
    return Response { status = 200, body = "ok" }
```

`accept()` blocks and there is no portable way to interrupt it, so `Stop`
opens a connection to the server's own address to wake it; that connection is
never served. `Stop` before `Listen` is an `Exception`.

**Why `Listen` does not simply block instead.** It was tried and measured:
joining the accept thread parks the program one frame *below* the handler
that would answer it. A pushed `Request` is dispatched to your handler by the
host, between the program's own statements — a thread parked inside a module
call is not between statements, so the request reaches the queue, nothing
dispatches it, and every connection times out into a 504. The waiting has to
happen where the host can still dispatch, which is why it happens in the host.

## Pushed into the program

```
Request { method, path, query, body, headers }
Log { source, level, message }
Exception { source, message }
```

`headers` is an object keyed by **lowercased** header name — HTTP names are
case-insensitive. Read a simple name with a dot (`req.headers.authorization`)
and a hyphenated one by index (`req.headers["content-type"]`). A header that
appears twice is joined with `", "`. `query` and `body` are still raw
strings; parsing either is a `url` or `json` module's job.

`Log` and `Exception` are the language's **common particles** — same shape
`http_client` pushes, so one handler serves both. A pushed class the program
does not handle is dropped, so a program that wants no diagnostics writes no
handler for them.

## The answer is the handler's return value

There is no `Respond` particle and no request id. A `Request` is answered the
way every particle in this language is answered — by returning one:

```code
Request { method, path, … } =>
    if path = "/health"
        return Response { status = 200, body = "ok" }
    return Response { status = 404, body = "no" }
```

| Returned | Sent |
|---|---|
| `Response { status?, body?, content_type? }` | as written; `status` defaults to 200, `content_type` to `text/plain; charset=utf-8` |
| `Response { status?, body_base64, content_type? }` | the bytes `body_base64` holds, decoded — for audio, an image, anything a text cannot carry (a text ends at its first zero byte). Not base64: 500, and a `Log` |
| an `Exception` — the handler failed, or returned one | **500** with an empty body; what went wrong is not told to the client |
| any other particle | 200 with an empty body — returning something is the program saying it handled the request |
| nothing — the handler ends without a `return` — or no `Request` handler at all | **404** — nobody claimed it |
| no answer within `response_timeout_seconds` | **504**, sent by the module |

This works because a pushed particle's answer crosses back through
`code_module_inbound_reply` (see `code_abi.h`), which is what this module was
the reason for. The alternative — a `Respond { id, … }` particle emitted back
— was built first and thrown away: it made every program carry an id it never
chose, to solve a correlation problem that is the module's, not the
program's.

## The decisions, and why

**One request at a time.** The accept loop handles a connection to completion
before taking the next. The program it serves is single-threaded: pushed
particles are dispatched one at a time by the host's drain, and a handler may
not re-enter another. Accepting concurrently would queue work the program
cannot start any sooner, and would let one slow client's request overtake
another's in the bounded inbound ring.

That is also why the pending request is a single slot rather than a map:
there is at most one caller waiting. The request is still pushed with a
number beside it (`code_abi.h` item 15), because a caller that was told 504
leaves an answer behind: that one goes to nobody, never to whoever is waiting
by then. The program carries nothing.

**A program cannot call its own server.** `emit Get … to http` blocks inside
`http_client`, and the drain that would deliver the `Request` only runs
between the program's own statements — so a self-request waits for a handler
that cannot start until the request finishes. A property of a single-threaded
program rather than a bug here, and the reason
`tests/http_server_module.rs` makes its requests from outside the process.

**No response headers.** A `Response` sets `status`, `body` and
`content_type`, nothing else. `http_client` has the same gap on its side;
both want more of the ABI's owned-key support wired through, which is a
larger change than either module. (Request headers arrived once
`code_object` began owning its key bytes, 2026-08-29.)

**No TLS, no keep-alive, no chunked bodies, no HTTP/2.** The parser reads the
request line, the headers, and the body length one of them declares.
Everything else is what a reverse proxy in front of this is for, and
saying so is more honest than a half-implementation that looks like it
handles them.

**Loopback by default.** A module that opened a program to the network the
moment it was linked would be making that decision for its caller. Saying
`host = "0.0.0.0"` is how a caller makes it.

**`Config` and `Listen` are separate.** Every stateful first-party module has
a `Config` setup particle (`jwt`, `fs`, `json_store`); this one adds `Listen`
because starting to serve is an *action* with its own failure mode (the port
is taken) distinct from *what* to serve as. It also means a euglena manifest
can deliver `Config` at cell startup while the app's own gene decides when to
`Listen` — configured is not the same as running. `Listen` earlier carried
the config fields directly; splitting them was worth the extra particle.

**A JSON body needs no support here.** String interpolation renders any value
as compact JSON, in both output modes:

```code
payload = { ok = true, items = [1, 2] }
return Response { status = 200, body = "$payload", content_type = "application/json" }
```

## Deliberately not here

- **No routing.** `path` is a string and `if` is in the language. A router
  that earns its own module can be written in `.code`.
- **No JWT, no sessions, no static files.** Each is its own module, or its
  own twenty lines of program.
- **No draining.** `Stop { }` ends the accepting and lets the program finish;
  it does not wait for a slow client or refuse new work first. The ABI has no
  shutdown call on purpose: a module that must be asked before the program may
  exit is a module that can hang it.

## Build

```sh
cargo build --release        # -> target/release/libhttp_server.so
```
