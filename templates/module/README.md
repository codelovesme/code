# greet — a native module for [Code](https://github.com/codelovesme/code)

A starting point for publishing your own module. Everything here works as it
stands: build it, run its fixture, and you have a module a program can `link`.
Then rename `greet` and replace the handler.

## Its license is yours to choose

This template is there to be copied, changed and published under your own name,
open or closed, free or sold. Say which license in `Cargo.toml`.

A built module carries a little of Code inside it (its `runtime.c`, through
`code-native`), so put one line where you list other people's software, or here:

```text
Includes Code, https://github.com/codelovesme/code.
Copyright 2026 Codelovesme. Code Language License.
```

## Build and test it

```sh
cargo build --release
cp target/release/libgreet.so tests/greet.so

code test tests/greet.code
```

It runs the fixture **both** ways, interpreted and compiled through LLVM: the
one invariant the language holds itself to is that every feature behaves
identically in both, and a module is not exempt. A module that works under only
one of them is broken, and the difference usually shows up as a lifetime bug
rather than a compile error. The compiled run also fails if anything your handler
allocated outlived the program.

## Say what it takes and answers

`tests/greet.json` is the module's manifest, and the `handler_contracts` in it
are its contract: each handler, the fields it reads, each class it answers and
that class's fields. Code refuses to link a module without one, checks every
program that uses yours against it, and turns an answer that is not what it
says into an `Exception`. So keep it in step with `src/lib.rs`; the fixture
tells you when it is not. The release's manifest takes it from this file.
[What goes in it](https://github.com/codelovesme/code/blob/main/docs/reference/writing-modules.md#capability-metadata).

## What to keep when you replace the handler

`src/lib.rs` is short, and each part of its shape is load-bearing:

- **`guarded` wraps every dispatch.** A module may never end the host
  program. This is a hard rule of the language rather than a courtesy, and it
  is not something you can uphold by being careful: a panic escaping an
  `extern "C"` function *aborts* rather than unwinding, so the host cannot
  catch it. `guarded` catches it on your side and turns it into an
  `Exception`. Without it, an `unwrap` on a `None` kills someone else's
  program.
- **A class you do not handle answers null**, not a complaint. The language
  tells the sender that nobody answered, in the same words for every module.
- **Failures come back as values.** `exception(out, "greet", "…")` returns an
  `Exception` particle the caller takes with `∈ Exception` straight under the
  `send`; otherwise it goes up from there. Nothing you return can end their
  program.
- **Do not validate the particle's shape before running.** A field that is
  not there reads as null, exactly as `.field` does in the language, so
  `Greet {}` is the same particle as `Greet { name = null }`. Ask one
  question about the value, not two about whether it was supplied.

Rust is the recommended language for a module precisely because of the first
point: `guarded` makes the promise keepable. C modules are possible — the ABI
is C (`code_abi.h`) — but there a forgotten NULL check segfaults and an
integer `100 / 0` raises SIGFPE, and nothing can catch either.

## Publishing

`.github/workflows/publish.yml` does it:

```sh
git tag v1.0.0
git push --tags
```

It builds the artifact, proves it loads through both output modes, writes the
`module.json` manifest `code install` reads, and attaches everything to a
GitHub Release. Then share the release URL — a consumer installs it with

```sh
code install https://github.com/YOUR-NAME/code-module-greet/releases/download/v1.0.0/greet.json
```

There is nothing central to register with, and nothing to ask permission for.
To have it install by name, `code install greet`, and shown in the module
catalog, [list it in the community index](https://github.com/codelovesme/code/blob/main/community/README.md).

## Renaming

`greet` appears in five places: `Cargo.toml` (`name`), `src/lib.rs` (the
`_class` match, the two `"greet"` source strings), `tests/greet.code`,
`tests/greet.json` (its name too), and `.github/workflows/publish.yml`
(`MODULE`).

## Reading

- [The language README](https://github.com/codelovesme/code/blob/main/docs/reference/README.md) — the
  particle model, `send`, and the error rules the points above come from.
- [`code_abi.h`](https://github.com/codelovesme/code/blob/main/src/code_abi.h)
  — the contract every module implements, and the authority when this README
  and the code disagree.
- [`code-native`](https://docs.rs/code-native) — the Rust API used here.
- The first-party modules —
  [`console`, `math`, `strings`, `http_client`](https://github.com/codelovesme/code/tree/main/crates/modules)
  — are the worked examples. `http_client` is the one to read for a module that does
  something genuinely fallible.
