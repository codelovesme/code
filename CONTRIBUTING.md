# Contributing to Code

Thank you for looking. Questions belong in
[Discussions](https://github.com/codelovesme/code/discussions), bugs and
proposals in [issues](https://github.com/codelovesme/code/issues/new/choose),
and vulnerabilities in a [private report](SECURITY.md). The
[code of conduct](CODE_OF_CONDUCT.md) holds in all of them.

## Before you write code

Open an issue first for anything that changes the language, a module's handlers
or the command line. Code leaves many things out on purpose
([what the language deliberately does not have](README.md#what-the-language-deliberately-does-not-have)),
and it is better to find that out before the work than after it. A bug fix, a
test or a correction to the documentation needs no issue.

## Build and test

You need Rust, LLVM 17 and a C compiler.

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

`cargo test` without `--workspace` skips most of the tests. A program must behave
the same interpreted and compiled, down to the text of an error, and the
fixtures in `tests/*.code` run both ways to hold it there. A change in behaviour
comes with a fixture.

[AGENTS.md](AGENTS.md) goes deeper: how native modules work, how the two output
modes are kept identical, and what has gone wrong before. It is written for AI
agents and is just as useful to people.

## Pull requests

Fork the repository, make a branch, and open a pull request against `main`. Say
what changes for someone who uses Code, and how you checked it. It merges when
the checks pass and the owner approves it.

## The contributor agreement

Your first pull request asks you to agree to the
[contributor agreement](CLA.md), by posting one comment. You keep the copyright
in what you wrote, and you give the project's owner permission to use it and to
license it, now and later. It exists so that Code has one owner who can answer
for the whole of its license, and never has to find every past contributor to
change a word of it. You are asked once.
