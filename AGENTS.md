# Working on `code`

For anyone who changes this repository, person or AI agent. `docs/reference/`
describes the language; this file describes working on it, and holds what the
source does not tell you.

## What this repository is

`code` is a small language: six value kinds shaped like JSON, one loop, no
functions, and two ways to run that must behave the same (`code run --interpret`
interprets, `code build` compiles through LLVM). The repository also holds its
modules (`crates/modules/`), its language server (`crates/code-lsp`), the crates
that embed it (`crates/code-native`, `crates/code-wasm`), the small front of the
command line (`crates/code-launcher`), its editors' extensions (`editor/`) and
its website (`site/`).

**The language knows no framework.** Things built on top of Code have their own
words, and those words stay out of this repository. The language says *module*,
*handler*, *particle* and *host*.

## Build and test

```sh
cargo build  --workspace
cargo test   --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
code format --check tests/
```

**Always `--workspace`.** The root manifest holds a `[package]` and a
`[workspace]`, so a plain `cargo test` runs the root package only and skips the
language server, `code-native`, `code-wasm` and `code-launcher` without a word.

**When a shared type changes** (a token, a tree node, a struct of the ABI), find
every exhaustive match over it, in every crate.

- `scripts/test-changed.sh` is the quick loop (`-n` only prints the plan). A
  change to a module runs that module's tests; a change to anything shared runs
  everything.
- `FIXTURES=console_,fail_emit cargo test --test run_language_tests` runs only
  the fixtures whose name starts with one of those, and builds only their modules.
- `tests/*.code` are the specification: each runs interpreted, built and built
  with `--release`, and a `fail_*` one pins the words of a refusal. **A change
  in behaviour comes with a fixture, and holds in both modes, down to the text
  of an error.**
- A released fixture is never edited, only added to (`scripts/promise.py`, and
  `tests/corrected-fixtures.txt` for the exceptions).
- **A test that runs a program has to run it told** (`CODE_TEST=1`, or
  `code_tell_failures()` in a page), or a failed `assert` is lost and the test
  cannot fail. `tests/failures.rs` proves that it can.
- `src/runtime.c`, `src/code_abi.h` and `src/borrowed_abi.rs` have copies in
  `crates/code-native/vendor/` that stay byte for byte the same
  (`tests/native_crate_vendor_sync.rs`).
- Each `crates/modules/<name>/` is a workspace of its own. Tests build them into
  one shared `target/modules/` through `tests/support/modules.rs`; never run a
  bare `cargo build` in a module's folder from a test.
- A module's page half (`page.mjs`) is compiled into `code`. After editing one,
  build `code` before building a program for a page.

## Where a thing is decided

One rule is kept in one place, so both modes refuse the same programs.

| Question | Where |
|---|---|
| Words, indentation, comments | `src/lexer.rs` |
| Syntax, and words for what Code leaves out | `src/parser.rs` |
| Names: what may be bound, shadowed, linked | `src/verify.rs` |
| What a file links, and from where | `src/loader.rs` |
| What a type holds | `src/types.rs`, and `type_holds` in `runtime.c` |
| What a name starts as; a type that changes | `src/infer.rs` |
| What a `send` gives, and what a handler is sure to get | `src/entry.rs` |
| Operations that cannot succeed, values nobody asked about | `src/doubts.rs`, `src/doubts/` |
| Everything `code check` reports | `src/diagnostics.rs` |
| Failures that go up | `src/failures.rs` |
| Running | `src/interpreter.rs`, `src/interpreter/` |
| Compiling | `src/codegen.rs`, `src/runtime.c` |

Syntax is read in more places than the parser. A change to a word, a comment or
a block also goes to `src/format.rs`, `crates/code-lsp/src/tokens.rs` and
`index.rs` (which read tokens, because an editor asks in the middle of a line),
`crates/modules/syntax/`, and the grammars in `editor/`.

**Use the lexer, never a text search, to change `.code` files in bulk.** The
same characters stand in texts and in comments.

## What each rule asks of the code

- **What a type holds** is asked in three places that have to agree: before the
  run (`label_mismatch`), in the interpreter (`Types::contains`) and in the
  runtime (`type_holds`).
- **Who asks about a failure** is decided once, by the parser
  (`Stmt::Send::asked`). Both modes and the checks read that flag only. A
  failure nobody asked about goes up as it is; the first place that had it is
  kept with it.
- **Every `send` is answered.** A handler that can run to its end is refused.
  Where nobody answers, the `send` has an `Exception`, made in one place per
  backend. Only a module that pushed a particle, and a host asked `Offer` by a
  guest, see the null itself.
- **`emit` only queues.** What is queued is heard between jobs, after what
  modules pushed, and never while a top level runs, but for between the rounds
  of a loop in it.
- **The checks may warn about a doubt, and refuse only what is certain.** A
  report about a program that is right is a bug in the analysis. What nobody
  could work out (`entry::UNSURE`) is never reported. Measure a new check over
  real programs before it is merged.
- **Following types can run without an end.** A type may hold itself. Bound the
  walk, and try a change to one with a limit on memory:
  `systemd-run --user --scope -p MemoryMax=4G …`.

## Writing a module

`docs/reference/writing-modules.md` is the guide. A module exports
`code_module_abi_version()` and `code_module_dispatch(out, particle)`, and uses
`code-native` for both.

- `guarded(&mut *out, "name", |out| …)` around the whole dispatch: **a module
  never panics through it and never ends the process.** What goes wrong is an
  answer, `exception(out, "name", &message)`.
- A class it does not know is `null(out)`, which the program sees as an
  `Exception`.
- A module with settings takes them in `Config { … }`, and refuses everything
  else until it has them.
- It behaves the same in both modes.
- **Waiting is the module's job.** A module that speaks first exports
  `code_module_serving`, and while that answers other than zero the program does
  not end at its last line: the host sleeps on its queue. Do not put a delay or
  a polling loop in the runtime for it.
- `math`, `strings`, `arrays` and `json` never call JavaScript: they are
  compiled for a page too.
- A page keeps the state of each link of a module apart. Rebuild the `.wasm` and
  its `host.mjs` together.

`contract.json` says what a module takes and answers, and `code check` holds
programs to it. Read the module's source when a handler changes: every early
answer without a field is a `∪ Null`. A field is required when the module
answers an error without it. Say what a list holds
(`Array of { name ∈ String }`), because `Array` alone has every program ask about
each part.

**A new module is wired in all of these**, and is half there when one is missing:

1. `crates/modules/<name>/` with `README.md` and `contract.json`
2. `FIRST_PARTY` in `src/module_install.rs`
3. `.github/workflows/publish-modules.yml`: the case that tries the released
   module, and the `setup` list if it takes a `Config`
4. `docs/reference/modules.md`, and one need in `site/module_needs.py`
5. the list in `tests/run_language_tests.rs`, a fixture, and
   `tests/<name>_module.rs`
6. `.github/workflows/ci.yml`, if its tests need a service

A part of `Cargo.toml` for `cfg(target_arch = "wasm32")` is what has it built for
pages.

## Hosting

A program can hold other programs: `link <expression> as name` inside a handler,
and `unlink`. `docs/reference/hosting.md` describes it; what bites:

- **The top level of a held `.code` program is lazy.** It runs at the first
  particle, not at the `link`. A host that wants it started sends it something.
- **In a page, a host links every module any of its guests uses**, not only its
  own. The page's halves come from what the host links. A guest that asks for a
  module the page does not have is not answered, and only a development build
  says so, on the console. On a machine a host furnishes its guests' modules
  explicitly, and a missing one is refused.
- A guest's source is the same whether it runs by itself or held.
- A held program's memory is given back when it is unlinked.

## Compiled code: what was measured

Performance here was measured, and some obvious ideas were slower. Know these
before changing `codegen.rs`:

- **Values.** A `CodeValue` is 16 bytes: a kind, whether it holds the heap, and
  one payload. A list or an object is one counted block. That layout is the ABI:
  changing it moves `CODE_ABI_VERSION`, and every module has to be built again.
- **Changing in place.** `+=`, a part's assignment and a slice change the block
  where it stands when its count is 1, and copy it otherwise. Nobody who holds a
  value ever sees it change.
- **Reading without copying.** `gen_operand` may answer a pointer into a
  container; never store it or hand it on.
- **Plain numbers.** Variables that only ever hold a number or a boolean are
  plain `double`s and bits (`src/kinds.rs`). A top-level name that a handler
  mentions stays a full value.
- **Checks in line only inside loops.** Everywhere else they make a page's
  program larger and nothing faster.
- **Two versions of an innermost loop.** The fast one has no slow paths: a check
  that fails leaves for the same statement in the general one. This is safe only
  because a statement changes what it changes *last*.
- **Fields by hash.** The program's own lookups compare a hash kept before each
  key. `find_field`, which modules reach, stays a plain comparison, because a
  module may carry another version of the runtime.
- **A function that can fail is not in `code_abi.h`.** A module could call it and
  the failure would be lost (`tests/module_abi_cannot_fail.rs`).
- **The WebAssembly backend is slow on long blocks**, so a long literal is cut
  into several (`bound_block`).
- **A page's stack is 1 MiB**, set in `link_wasm`. Each nested `send` keeps its
  caller's frame, so a very deep chain still ends it.
- **A warm `code run` does not load LLVM.** `code-launcher` checks the saved
  inputs and starts the built program; `src/run_cache.rs` is the one check both
  use. Anything a build reads has to be recorded there.
- **Freed memory goes back to the system** while a program waits
  (`code_give_memory_back`). A count of blocks does not show what a process
  holds; `tests/idle_memory.rs` reads the process.

`benchmarks/` holds the programs. Compare release builds on one quiet machine,
report every result, and weigh a small gain against the code it needs. **Speed
never costs reliability.**

## Versions and releases

Two numbers: the version of the language (`LANGUAGE_VERSION` in `src/lib.rs`,
moved only by a commit that changes the language) and that of the release.
`docs/reference/versions.md` is the promise, and `scripts/promise.py` holds every
change to it.

`scripts/bump-version.py X.Y.Z` raises every manifest at once and writes the
outline of `docs/releases/X.Y.Z.md`; a tag without that file does not release. A
tag publishes to package registries and cannot be taken back. Modules that did
not change since the last release are taken from it instead of built again, and
all of them are tried with the new `code`.

## How we work

- Measure before you explain. Use `gdb` and `valgrind` early.
- A crash is understood before it is fixed or taken back. Never merge a program
  that crashes.
- A comment says why the code is as it is. What it used to be, and who asked for
  it, belongs to neither the comments nor the documentation.
- Commit messages say what changes and why.
- Changes go through a pull request, and merge when the checks pass.
- `.github/workflows/dependencies.yml` fails when a lock file holds a package
  with a published advisory, or when a workflow names an outside step by a tag
  instead of its commit.
