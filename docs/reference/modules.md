# Modules

A program is made of modules: `.code` files, and native ones that are written
in another language. **A `link` does one thing, whichever it is**: it gives
this file a name for the module, and what is sent to that name is answered by
it. The module is the one the program has: the first link that reaches it opens
it, and the others are of the same. A [`link new`](#one-module-or-one-of-your-own)
opens one of its own.

**Code modules** are `.code` files. **A module's names are its own** — all of
them. What a link reaches is the module's *handlers*, and nothing else.

If an unavailable variable is declared at the top
level of another linked source file, the pre-run error names the declaring file.
This is a visibility hint; it does not make the binding accessible across
module boundaries.

```code greeter.code
| greeter.code
greeting = "hello"

Greet { who ∈ String } =>
    return Reply { text = greeting + " " + who }
```

```code
link "greeter" as greeter

send Greet { who = "ada" } to greeter get r
assert r.text = "hello ada"
```

The name holds nothing to read. It is an **empty object** — a field off it
answers null the way any missing field does:

```code
link "greeter" as m
assert m = {}
assert m.greeting = null
```

There is no `export`, and with it no question of which half of a module is
public.

**A link is a wall in both directions.** A module cannot name anything in the
file that linked it, and nothing of its own travels up either. What it has to
say to who links it, it says with [`emit … to base`](#to-who-links-this-file),
which reaches handlers, never names.

So there are three to go to, and each is one place:

| | |
|---|---|
| `to this` | the file it is written in |
| `to <name>` | what this file links by that name |
| `emit … to base` | the files that link this one |

None of them goes any further. A file that does not handle what it is sent does
not pass it on: what another file handles and this one does not is refused
before the run (`handled-elsewhere`).

A `.code` file may be linked without a name. It runs, its handlers hear what is
[emitted](particles.md#emit), and nothing can be sent to it.

That world is the module's, and it is where its handlers live:

```code counter.code
| counter.code
count = 0                     | private, and it survives the link

Bump { by ∈ Number } =>
    count = count + by            | the file it was written in
    return Bumped { total = count }
```

```code
link "counter" as counter
send Bump { by = 2 } to counter get r
assert r.total = 2
```

A handler belongs to the file it was written in, and that file's top level
is its whole world — still there long after the `link` that ran it, because
the statements are over and the handlers are not. Two modules can each keep
a `count` and neither can reach the other's.

Two files may link each other; each runs its top level once. `link` is top-level
only for a source module. (A native module may also be linked from inside a
handler, while the program runs — see [Linking while the program
runs](hosting.md).)

**Native modules** are shared libraries that provide handlers, written in C
against [`src/code_abi.h`](../../src/code_abi.h) or in Rust against the
[`code-native`](https://crates.io/crates/code-native) crate. They require an
alias, and are reached by `send`:

```code
link "console" as term
send Print { value = "hello" } to term get r
assert r.value = 5                | bytes written

link "math" as m
send Sum { value = [1, 2, 3] } to m get n
assert n.value = 6
```

## One module, or one of your own

A module has state: its settings, its connection. A program links one `mongodb`
in ten files and has one connection, set up in one place:

```code save.code
| save.code
link "counter" as counter

Save =>
    send Bump { by = 1 } to counter
    return Done
```

```code
link "counter" as counter
link "save" as save

send Save to save
send Bump { by = 1 } to counter get r
assert r.total = 2                | one counter, in both files
```

Which link opens it makes no difference to any of them. Its top level runs
where the first one stands.

**`link new` opens another**, which no other link is of:

```code
link new "counter" as apples
link new "counter" as pears

send Bump { by = 2 } to apples get a
send Bump { by = 5 } to pears get p
assert a.total = 2 and p.total = 5
```

An application wanting two databases writes `link new` for the second. In a file
the program has two of, each has its own. Of a module that keeps nothing, such
as `strings`, one is as good as two.

Two links of a file that say the same path are two names for one module;
`code check` warns of it (`linked-twice`), since what is set up through one name
is set up for the other.

**The name is its file's own**, like every name in it. Two files may call two
things `store`, or one thing by two names. What a file links cannot be reached
by that name from another file: each file links what it uses, so it can be read,
checked and built alone. In one file, linking another under a name already taken
is refused before the program starts. So is giving the name to a value, above
the link or below it.

## What a linked file's links are of

A file that keeps something links a store of its own. Who links that file can
have it use another, with a line under the link:

```code history.code
| history.code
link "counter" as tally

Add =>
    send Bump { by = 1 } to tally get now
    return Added { total = now.total }
```

```code tens.code
| tens.code
count = 0

Bump { by ∈ Number } =>
    count += by * 10
    return Bumped { total = count }
```

```code
link "tens" as tens
link "history" as history
    use tens for tally

send Add to history get r
assert r.total = 10
```

**`use mine for its`**: what the linked file calls `its` is now what this file
calls `mine`. Both are names of links, each in its own file, and `mine` is linked
above. It need not be the same module, nor a module of the same kind. It has to
handle what the linked file sends there, and what it lacks is named before the
run (`'tens.code' does not handle …`). That is also how a test gives a file a
database that is none: the file does not know.

Several go under one link, a line each. One file is one module, so what one link
says of it holds for every link of it; two that say different things are
refused, and one of them wants a `link new`. So is a `use` for what the file
opens with `link new`: that is its own.

## To who links this file

A file does not know who links it, so it cannot ask them anything. It can tell
them:

```code stock.code
| stock.code
left = 3

Sell { count ∈ Number } =>
    left = left - count
    if left < 2, emit Low { left = left } to base
    return Sold
```

```code
link "stock" as stock

Low { left ∈ Number } =>
    assert left = 1
    return Noted

emit Sell { count = 2 } to stock
```

`emit … to base` goes to every file that links this one and handles it. It waits
for nothing and brings nothing back, and that nobody is there, or nobody
handles it, is fine. What needs an answer is sent to a module, which the file
links; who links the file may put its own there with `use`.

## Native modules in a program

A native module may also export **variables** (constants), read as ordinary
fields on the alias. They are deep-copied into the host at `link` time, so
`m.answer` is a plain value rather than a live reference into the module:

```text
link "measures" as m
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

```code greet.code
| greet.code
Greet { who ∈ String } =>
    return Reply { text = "hello $who" }
```

```sh
cdlvsm code build greet.code --target shared     # -> build/libgreet.so, build/libgreet.json
```

The second file says what the module takes and answers, as the headings and the
`return`s have it. A program that links the library is
[checked against it](types.md#what-is-checked-and-when), and is
refused without it: the two files go together.

```code
link "libgreet.so" as g
send Greet { who = "ada" } to g get r
assert r.text = "hello ada"
```

Asking for the container is asking for the library — there is no separate
flag. Its names stay its own, the same rule a source `link` follows, so the
library reports no values at all and the alias is the same empty object.

**A library is a file like any other to who links it.** What it says `to base`
reaches every file of the program that links it, and `use mine for its` gives a
`.so` a module of yours for one of its links, whatever it is written in. (Not a
`.a`: that one is part of the program already.)

Its own links are its own. A `.code` file it links is built into it. A native
module is opened when the library is, and looked for by its name: beside the
library, in the `.code/modules/` of the project it lies in, in that of the
program, in `$CODE_MODULE_PATH`, and in `~/.code/modules/`. The version it was
built with comes first, then the newest there is. So a library can be taken to
another machine, with its modules beside it or without.

## Native modules by name

`link "math" as math` names the module, not a file. If there is a `math.code`
it is that, compiled with the program as always. Otherwise it is the native
module `math`, and **the kind of build decides which of its files is meant**:

| Build | `link "math"` is |
|---|---|
| `code build` (an executable) on Linux, and the program `code run` builds | `math-linux-x86_64.a`, linked into the program |
| the same on macOS and Windows | `math-macos-arm64.so`, `math-windows-x86_64.so`: opened beside it, since a release has no `.a` for them |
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
A `link new` of a linked-in module works when it offers an instance per link, or
keeps no state; one that keeps state and offers neither is refused.

## Published modules

| Module | What it does |
|---|---|
| [`console`](../../crates/modules/console/README.md) | Print one line to wherever this program's output goes — stdout on a machine, the page's console in a browser |
| [`canvas`](../../crates/modules/canvas/README.md) | Bounded 2D command frames and pointer coordinates in a browser |
| [`dom`](../../crates/modules/dom/README.md) | A page drawn from a value: a tree of tags, attributes and text, with its stylesheet in the same particle and nothing else in either |
| [`guest`](../../crates/modules/guest/README.md) | One application running inside another in a browser — the same two questions a machine host answers, where there is no dlopen and a container stands in for a process |
| [`math`](../../crates/modules/math/README.md) | Numeric utilities |
| [`random`](../../crates/modules/random/README.md) | Random numbers, a pick and a shuffle, repeatable from a seed |
| [`arrays`](../../crates/modules/arrays/README.md) | Array utilities |
| [`strings`](../../crates/modules/strings/README.md) | Text utilities |
| [`time`](../../crates/modules/time/README.md) | Stateless clock queries, separate from timer |
| [`env`](../../crates/modules/env/README.md) | The environment, so a port or a secret comes from the deployment rather than the source |
| [`json`](../../crates/modules/json/README.md) | Parse JSON text, or pretty-print it — the two things string interpolation's compact rendering can't do |
| [`crypto`](../../crates/modules/crypto/README.md) | Bcrypt password hashing and verification, and random codes |
| [`uuid`](../../crates/modules/uuid/README.md) | Time-ordered version-7 UUIDs, and reading one back |
| [`jwt`](../../crates/modules/jwt/README.md) | Sign and verify HS256 JSON Web Tokens |
| [`markdown`](../../crates/modules/markdown/README.md) | CommonMark + GFM to HTML, with a table of contents and a split-by-heading |
| [`xml`](../../crates/modules/xml/README.md) | XML text, such as an RSS or Atom feed, into a tree of elements |
| [`regex`](../../crates/modules/regex/README.md) | Match, find, replace and split by pattern, in linear time |
| [`csv`](../../crates/modules/csv/README.md) | Rows of text in and out |
| [`fs`](../../crates/modules/fs/README.md) | Files and directories under a sandboxed base directory |
| [`json_store`](../../crates/modules/json_store/README.md) | A file-backed key-value store, one readable JSON file per key |
| [`blob_fs`](../../crates/modules/blob_fs/README.md) | `blob_storage`'s handlers kept as plain files on a disk |
| [`vacuole`](../../crates/modules/vacuole/README.md) | An in-process key→value store with a byte budget that names what it evicts |
| [`process`](../../crates/modules/process/README.md) | Run a command and capture its output, or spawn and track a child |
| [`git`](../../crates/modules/git/README.md) | Init, clone, commit, push and status over the system `git`, with a `Config` that checks the repository's state first |
| [`mailer`](../../crates/modules/mailer/README.md) | Send email over SMTP, any provider |
| [`azure_mailer`](../../crates/modules/azure_mailer/README.md) | The same `Send`, through Azure Communication Services, for when a connection string is the credential you have |
| [`oauth`](../../crates/modules/oauth/README.md) | The OAuth 2.0 authorization-code flow for one provider |
| [`mongodb`](../../crates/modules/mongodb/README.md) | Documents and a key/value layer over a MongoDB collection |
| [`blob_storage`](../../crates/modules/blob_storage/README.md) | Put, get, list and delete objects in S3-compatible storage |
| [`azure_blob`](../../crates/modules/azure_blob/README.md) | The same put, get, list and delete against Azure Blob Storage, for the one store that does not speak S3 |
| [`media`](../../crates/modules/media/README.md) | The page's microphone and camera, with the recording arriving as its own particle because it does not exist when it is asked for |
| [`cloud_drive`](../../crates/modules/cloud_drive/README.md) | Google Drive: the OAuth flow, quota, upload, download, list, delete |
| [`interpreter`](../../crates/modules/interpreter/README.md) | Source text loaded as a linked program of its own — talked to with particles, unloaded again; what a base module uses to run rules or plugins a person wrote into it while it runs |
| [`mqtt`](../../crates/modules/mqtt/README.md) | A broker's messages arriving as the particle the program named, and particles published onto it — the house's sensors and switches, over Mosquitto — and a will the broker publishes if the program vanishes |
| [`ntfy`](../../crates/modules/ntfy/README.md) | A push notification to a phone through an ntfy server — a sensor's battery is low, a door was left open |
| [`tty`](../../crates/modules/tty/README.md) | The terminal as a screen: keys pushed in as the particle the program named, rows of styled text drawn out, only what changed |
| [`syntax`](../../crates/modules/syntax/README.md) | Code source as coloured spans, by the language's own lexer, still coloured while it does not lex |
| [`pty`](../../crates/modules/pty/README.md) | A shell on a pseudo-terminal: keys in, its screen out as coloured spans — an editor's integrated terminal |
| [`localai`](../../crates/modules/localai/README.md) | Chat completions and audio transcription over an OpenAI-compatible endpoint |
| [`http_client`](../../crates/modules/http_client/README.md) | The seven HTTP methods, and `Exception`/`Log` pushed back |
| [`http_server`](../../crates/modules/http_server/README.md) | Requests pushed in, answered by what a `Request` handler returns |
| [`net_server`](../../crates/modules/net_server/README.md), [`net_client`](../../crates/modules/net_client/README.md) | A configured destination, then particles sent to it and their answers back, with no protocol of their own and no policy — authentication and authorization are a chain of handlers, because that is where a user and their permissions can be read |
| [`searchxng`](../../crates/modules/searchxng/README.md) | Bounded queries against a configured SearXNG endpoint |
| [`api_registry`](../../crates/modules/api_registry/README.md) | Cached search over the public OpenAPI registry |
| [`objects`](../../crates/modules/objects/README.md) | An object used as a map: whether a key is there, dropping one, its keys and values as lists |
| [`timer`](../../crates/modules/timer/README.md) | A particle sent back later, after a delay the program names |
| [`membrane`](../../crates/modules/membrane/README.md) | The door of an application that is held: what it asks goes to the program that holds it |
| [`window`](../../crates/modules/window/README.md) | A window of its own on the desktop, drawn from the same rows as `tty` |
| [`router`](../../crates/modules/router/README.md) | The page's address: where it is, going elsewhere, and hearing that it changed |
| [`storage`](../../crates/modules/storage/README.md) | The page's `localStorage`: small texts that last |
| [`indexeddb`](../../crates/modules/indexeddb/README.md) | The page's database, for more than `storage` holds |
| [`clipboard`](../../crates/modules/clipboard/README.md) | The page's clipboard: copying a text, reading one |
| [`telemetry`](../../crates/modules/telemetry/README.md) | What went wrong on a page, kept and sent |

Seven of these ship a `<name>_mock` twin — `mailer_mock`, `oauth_mock`,
`mongodb_mock`, `blob_storage_mock`, `cloud_drive_mock`, `git_mock`,
`localai_mock` — same particles and results, but no SMTP server, no
provider, no database, no object store, no Google, no `git`, no model
server: state lives in memory for the life of the process. Link one in place
of the real module to run an app with zero credentials.
`code install <name>` fetches one into `./.code/modules/`, pinned by sha256
in `./.code/lock.json`; `--global` puts it in `~/.code/modules/` instead. A
name that is no first-party module's is looked up in the
[community index](../../community/README.md), a reviewed list of modules other
people publish; any module installs by the URL of its manifest. An
installed module is linked by name — `link "console" as term` — and the
lockfile maps that to the platform asset it pinned; `link` also resolves
against a fixed chain — the script's own directory, then the nearest
project's `.code/modules/`, then `$CODE_MODULE_PATH`, then `~/.code/modules/`
— so where a module came from is always answerable.
