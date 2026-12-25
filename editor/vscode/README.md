# Code Language — VS Code extension

Syntax highlighting, inline diagnostics, completion, hover, go to definition,
find references, rename, outline, formatting and debugging for the [Code](../../README.md) programming language's `.code`
files.

Everything heavy — all of the above but the highlighting — lives in [`code-lsp`](../../crates/code-lsp), the official language server
built from **this repository**. This extension is deliberately thin: it finds
and launches that binary and stays out of its way. The
[release workflow](../../.github/workflows/publish-editor-vsix.yml) builds
`code-lsp` from the same checkout and bundles it in the VSIX, so the extension
and its language server come from one version. Local packaging must supply the
server binaries too; `vsce package` does not build `code-lsp`.

## Install

Download `code-language-<version>.vsix` from the matching
[Code release](https://github.com/codelovesme/code/releases). In VS Code, open
the Command Palette, choose **Extensions: Install from VSIX...**, and select
that file. The release workflow attaches the VSIX to GitHub Releases; it does
not publish it to Microsoft Marketplace or Open VSX.

For terminal installation, invoke the **Visual Studio Code** executable with
`--install-extension /path/to/code-language-<version>.vsix`. Its command is
also usually named `code`; the Code language CLI does not install VS Code
extensions. The Command Palette path avoids that name collision.

Release packages bundle servers for Linux x86_64 and macOS arm64. Other
platforms need a compatible `code-lsp` selected with `codelanguage.server.path`.
If no bundled server is found, the extension also tries `PATH` with a warning.
For local builds and packaging, follow the
[release workflow](../../.github/workflows/publish-editor-vsix.yml), including
its server-bundling steps.

## Diagnostics

The server reports lexer/parser errors, undefined
variables and scope errors, type mismatches and inferred type changes, and
statically known local handler/field typos. It uses the same verifier and static
checker as the language CLI. `codelanguage.server.path` runs another server
than the one the extension carries.

Open buffers take precedence over files on disk. For an imported source file,
the server uses a containing `main.code` that links it, or another open entry
that reaches it, to check the complete program's handler table. Otherwise the
file is checked on its own. Each file keeps its own variable scope. Errors in
an imported file are attached to that file, and changing an open dependency
refreshes the other open files too. Saving an entry re-reads closed dependencies.

Native modules remain opaque message targets: the server neither loads them
nor checks their availability or native message contracts. Use the CLI for
module resolution/build validation. Dynamic messages retain normal dispatch
semantics. The server never executes your program while you edit it.
Only debugging runs it.

## What the server answers

| In the editor | What it does |
|---|---|
| Completion | The names seen where you are, handlers, particles and `type`s. After `emit`, what somebody takes, a linked module's handlers included; after `to`, who takes it, first. Inside `Name { … }`, the fields it has and you have not written; inside `get { … }`, the fields of the answer; after `name.`, the fields of what it holds |
| Hover | A name with its type, a handler with its fields and the comment above it, a module's handler with what it answers |
| Go to definition | A name, a handler, a field, a `type`, a linked file |
| Find references | The same, in every file of the program |
| Rename | A name (in the texts it is spliced into too), a handler, a `type`, a field |
| Outline | The handlers and `type`s of a file |

It goes on answering while a line is unfinished. What a linked native module
takes and answers is read from its manifest: the project's lockfile for an
installed one, or `<name>.json` beside it.

A rename changes every place or none. Where it cannot know them all it says
why and changes nothing: a particle of a module, a class whose name is also
written as a text, a particle kept in a value whose readers it cannot follow,
a file that was installed.

## Debugging

Click left of a line number to set a breakpoint, and press F5. The open `.code`
file runs and stops there; no `launch.json` is needed. Where a project has a
`main.code`, *Run and Debug* offers that too.

| At a stop | |
|---|---|
| Variables | The handler's names; the particle it was given; the last `emit` it made, with the answer; the file's names |
| Call stack | The `emit`s that led here |
| Step over, into, out | One statement; into the handler of an `emit to this`, or into a linked file; back to who asked. An `emit` to a module is one step |
| Watch, hover, debug console | Any value a program can write with the names seen there. It changes nothing |

A breakpoint may have a condition. One on a line where no statement starts
moves to the next that has one. Under *Breakpoints* you choose whether to stop
at the error that ends the program (on) and at every handler that fails (off).

A `launch.json` can say more:

| Key | Meaning |
|---|---|
| `program` | The file, or a project's directory |
| `args` | The program's own words, as after `--` of `code run` |
| `cwd` | Where it runs; the program's own directory unless given |
| `env` | What to add to its environment |
| `stopOnEntry` | Stop at the first statement |

What the program prints is in the debug console. It has nothing to read there:
a program that asks the terminal for something is run in one.

## Symbols

Code writes `≠`, `≤`, `≥`, `∈`, `∉`, `∪` and `…`, and no keyboard needs to have
them. They are put in as you type:

| Type | Get |
|---|---|
| `!=` `<=` `>=` | `≠` `≤` `≥` |
| `==` | `=` |
| `\in` `\notin` `\union` | `∈` `∉` `∪` |
| `...` | `…` |

Not inside a string or a comment. Undo gives back what was typed, and
`codelanguage.symbols` turns it off. Formatting a document does the same for
what was pasted.

## Settings

| Setting                         | Meaning                                                                        |
|---------------------------------|--------------------------------------------------------------------------------|
| `codelanguage.server.path`      | Launch a specific `code-lsp` binary instead of the bundled one (dev escape hatch — pin a particular build without touching the bundled binary) |
| `codelanguage.symbols` | On by default: `!=` becomes `≠` as it is typed, and so on |
| `codelanguage.trace.server` | Off by default; turn on `verbose` to inspect raw protocol traffic when debugging |

The bundled binary is looked up under `server/<platform>/code-lsp` inside the
extension directory (e.g. `server/linux-x64/code-lsp`); its executable bit is
forced back on at startup, since archive extraction does not guarantee it. If
it is missing the extension warns once and falls back to a plain `code-lsp` on
your `PATH` — behaviour then tracks that server's version,
which is fine accidentally for one session but not worth leaving: point
`codelanguage.server.path` at a matching binary if you need it permanently.

## License

GPL-3.0-or-later, the same license as the rest of this project — see
[`LICENSE`](LICENSE).
