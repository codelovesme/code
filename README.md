<p><img src="site/logo.png" alt="" width="72"></p>

# Code

A small language made to be read. Compose programs from modules that answer
messages. Use the interpreter, compile to native code, or target WebAssembly.

[![Release](https://img.shields.io/github/v/release/codelovesme/code)](https://github.com/codelovesme/code/releases/latest)
[![CI](https://github.com/codelovesme/code/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/codelovesme/code/actions/workflows/ci.yml?query=branch%3Amain)
[![License: Code Language License](https://img.shields.io/badge/license-Code%20Language%20License-blue)](LICENSE)

```code
link "console.so" as term

Divide { a, b } =>
    return Quotient { value = a / b }

loop b over [2, 0]
    emit Divide { a = 10, b = b } to this get r
    if r is Quotient, emit Print { value = "10 / $b is $r.value" } to term
    if r is Exception, emit Print { value = "10 / $b: $r.message" } to term
```

```text
10 / 2 is 5
10 / 0: division by zero
```

On Linux, install it with:

```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh && ~/.local/bin/cdlvsm install code
```

macOS, Windows and your first program: [Installing Code](docs/reference/install.md).

- **[Playground](https://codelovesme.github.io/code/playground.html)**: write and run in the browser, nothing to install.
- **[Lessons](https://codelovesme.github.io/code/learn.html)**: from a first program to a small application.
- **[Reference](docs/reference/README.md)**: the whole language, a file for each part.
- **[Why Code](docs/reference/why.md)**: what is different, what it costs, and when not to use it.
- **[For people who know another language](docs/reference/from-another-language.md)**: a function, an `else`, a `while` or a `try`, and what to write instead.
- **[For a coding agent](skills/code-language/SKILL.md)**: the language in one file, also a skill.
- **[Built with Code](https://codelovesme.github.io/code/#built-with-code)**: applications to try, and how they are made.

## Building from source

You need Rust, LLVM 17 and a system C compiler:

```sh
cargo build --release --workspace # target/release/code-launcher + code
cargo test --workspace            # runs every tests/*.code fixture in both modes
```

> **Working on this repo (human or AI)?** Read [`AGENTS.md`](AGENTS.md) first:
> build and test invariants, the native-module ABI, both hosting models, and
> the hard-won gotchas that are not derivable from the source.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and propose a change.
Questions, and things made with Code, are welcome in
[Discussions](https://github.com/codelovesme/code/discussions). Report a
vulnerability [privately](SECURITY.md).

## Repository layout

```text
src/            the language: lexer, parser, ast, interpreter, codegen (LLVM),
                loader (modules), native (dlopen), runtime.c + code_abi.h
tests/          *.code fixtures (the spec) + the harnesses that run them
crates/
  code-wasm/    interpreter-only build for the browser playground (npm)
  code-native/  the crate for writing native modules in Rust (crates.io)
  code-lsp/     diagnostics, completion, hover, navigation, rename, outline,
                semantic tokens and formatting, over the real
                lexer/parser and the same `code format` the CLI runs; and
                the debugger, over the interpreter
  modules/      the published modules, and the `_mock` twins of those that need an account
editor/         the Visual Studio Code extension, a tree-sitter grammar, and
                setup for Neovim, Helix and Zed
site/           the playground; build.py embeds tests/*.code as examples
skills/         the language in one file, for a coding agent
templates/      module/ — a working starting point for publishing your own
docs/reference/ the language, a file for each part; the site shows them as pages
docs/todo/      open tasks, one file each, written to be picked up cold
```

`src/ast.rs` carries the design decisions and their reasons per construct;
`src/runtime.c`'s header comments cover the compiled value model and its
refcounting rules.

## License

Code is under the [Code Language License](LICENSE). In plain words:

- **What you write in Code is yours.** Ship it closed or open, free or paid. The
  same goes for the modules you write.
- **Code may go with it.** Put any part of Code inside what you build, or pass
  its releases on as they are: in an image, a package, a site that teaches it.

| Copy of Code | Where it may go |
|---|---|
| Unchanged | anywhere, under the name Code |
| Changed | inside an application that is not itself a programming language or a developer tool |
| A changed module of this repository | published as a module for Code, under a name of your own |

The one condition is this credit, where you list other people's software:

```text
Includes Code, https://github.com/codelovesme/code.
Copyright 2026 codelovesme. Code Language License.
```

**What it does not allow** is republishing Code: as your own, under another name,
as a changed language or developer tool, or its source in another place. A fork
on GitHub to prepare a contribution is fine.

The releases up to v2.41.2 were published under GPL-3.0 and stay available under
it. An earlier, different language that shared the name is archived on the
[`archive-old-language`](https://github.com/codelovesme/code/tree/archive-old-language/old)
branch, also under GPL-3.0.
