# Modules

**Code modules** are `.code` files. **A module's names are its own** — all of
them. What a link reaches is the module's *handlers*, and nothing else.

If an unavailable variable is declared at the top
level of another linked source file, the pre-run error names the declaring file.
This is a visibility hint; it does not make the binding accessible across
module boundaries.

```code greeter.code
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

```code counter.code
| counter.code
count = 0                     | private, and it survives the link

Bump { by } =>
    count = count + by            | the file it was written in
    return Bumped { total = count }
```

```code
link "counter"
emit Bump { by = 2 } to this get r
assert r.total = 2
```

A handler belongs to the file it was written in, and that file's top level
is its whole world — still there long after the `link` that ran it, because
the statements are over and the handlers are not. Two modules can each keep
a `count` and neither can reach the other's.

`link` is top-level only for a source module. Cycles and duplicate links
are errors. (A native module may also be linked from inside a handler, while
the program runs — see [Linking while the program runs](hosting.md).)

**Native modules** are shared libraries that provide handlers, written in C
against [`src/code_abi.h`](../../src/code_abi.h) or in Rust against the
[`code-native`](https://crates.io/crates/code-native) crate. They require an
alias, and are reached by `emit`:

```code
link "console.so" as term
emit Print { value = "hello" } to term get r
assert r.value = 5                | bytes written

link "math.so" as m
emit Sum { value = [1, 2, 3] } to m get n
assert n.value = 6
```

## A name is a module

A module has state — its settings, its connection — so linking one is not
attaching a piece of code, it is bringing something into being. Two names are
therefore two of them:

```code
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

```text
link "measures.so" as m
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
Greet { who } =>
    return Reply { text = "hello $who" }
```

```sh
code build greet.code --target shared     # -> build/libgreet.so
```

```code
link "libgreet.so" as g
emit Greet { who = "ada" } to g get r
assert r.text = "hello ada"
```

Asking for the container is asking for the library — there is no separate
flag. Its names stay its own, the same rule a source `link` follows, so the
library reports no values at all and the alias is the same empty object.

## Native modules by name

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

## Published modules

| Module | What it does |
|---|---|
| [`console`](../../crates/modules/console/README.md) | Print one line to wherever this program's output goes — stdout on a machine, the page's console in a browser |
| [`canvas`](../../crates/modules/canvas/README.md) | Bounded 2D command frames and pointer coordinates in a browser |
| [`dom`](../../crates/modules/dom/README.md) | A page drawn from a value: a tree of tags, attributes and text, with its stylesheet in the same particle and nothing else in either |
| [`guest`](../../crates/modules/guest/README.md) | One application running inside another in a browser — the same two questions a machine host answers, where there is no dlopen and a container stands in for a process |
| [`math`](../../crates/modules/math/README.md) | Numeric utilities |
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
installed module is linked by name — `link "console.so" as term` — and the
lockfile maps that to the platform asset it pinned; `link` also resolves
against a fixed chain — the script's own directory, then the nearest
project's `.code/modules/`, then `$CODE_MODULE_PATH`, then `~/.code/modules/`
— so where a module came from is always answerable.
