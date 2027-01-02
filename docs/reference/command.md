# The code command

## Every command

```sh
cdlvsm code init                                  # scaffold here; `code init demo` in ./demo
cdlvsm code run program.code                      # run a file (built and cached first)
cdlvsm code run                                   # ...or a project: ./main.code
cdlvsm code run --interpret                       # interpret instead (CODE_RUN=interpret)
cdlvsm code run --no-check                        # run it even with an error `code check` can prove
cdlvsm code run program.code -- notes.txt --all   # words for the program: `env`'s Args reads them
cdlvsm code build program.code                    # -> ./build/program
cdlvsm code build                                 # -> ./build/<this directory>
cdlvsm code build --no-check                      # ...and the same for a build
cdlvsm code build program.code --target wasm      # -t; exe | shared | static | wasm
                                           # ...also writes host.mjs beside it
cdlvsm code build program.code -o out/thing        # --output is the same flag
cdlvsm code build program.code --release          # -r; -O2, the default is unoptimized
cdlvsm code test                                  # run every fixture in ./tests
cdlvsm code check                                 # static handler diagnostics as JSON
cdlvsm code handlers                              # describe source and linked modules as JSON
cdlvsm code doc                                   # the same as a page to read, doc.html
cdlvsm code repl                                  # run what you type, line by line
cdlvsm code test tests/parser.code                # ...or just the ones you name
cdlvsm code format src/ program.code              # canonical layout, rewritten in place
cdlvsm code format --check tests/                 # writes nothing; non-zero if any differ
cdlvsm code install console                      # fetch a module into ./.code/modules
cdlvsm code install dom --platform wasm32         # ...the archive a browser build links in
cdlvsm code install                               # ...every module the lock names, after a clone
cdlvsm code upgrade                               # ...and from this release, after a new one
cdlvsm code list                                  # what's installed
cdlvsm code uninstall console
code --help                                # or `code help build`, `code build -h`
code --version                             # the release, and the language it is of
```

`run` and `build` take either a **file** or a **directory**, and default to
`.`. A directory means its `main.code`. Artifacts always go in a `build/`
directory beside what you named, called after it — `code build src/x.code`
writes `src/build/x`, `code build demo` writes `demo/build/demo` — so a build
is never loose next to the source and deleting one is deleting one
directory.

`code init` writes three files and nothing else: a `main.code` that **runs
as written** (the obvious template prints, printing needs a module, and a new
project whose first act is a failed `link` is a bad first minute), an empty
`.code/lock.json` — `.code/` is what marks the project root that `link` and
`code install` resolve against — and a one-line `.gitignore` for the
installed binaries and `build/`, keeping the committed lockfile and dropping
what it can reproduce. An existing file is a
refusal, never a merge.

The LLVM backend is a Cargo feature (`llvm`, on by default). Without it you
get an interpreter-only build — which is what
[`crates/code-wasm`](../../crates/code-wasm) is, the engine behind the
[playground](https://code.codeloves.me). `code build` also needs a
system `cc` at runtime, since it hands off final linking.

## Trying a line

`code repl` runs what you type, line by line, in the directory you are in:

```text
> x = 20
> x + 1
21
> Double { n ∈ Number } =>
...     return Doubled { n = n * 2 }
...
> send Double { n = x } to this
Doubled { n = 40 }
> x = "text"
error: 'x' holds a Number and is given a String here — a name keeps the type it starts with …
```

A name keeps its value for the lines after it, a value on its own is shown,
and so is the answer of a `send` that nothing `get`s. An error is reported
and the session goes on with what it had. A line that ends in `=>`, and an
`if` or a `loop`, waits for its body, which an empty line ends. The rules are
those of a file: what a line adds is checked before it runs. One thing
differs: a handler or a `type` given again takes the place of the first.

`link` works as in a file, and what a module sends by itself, a timer that
goes off, reaches its handler while nothing is typed. A `.code` file is read
once, when it is linked. The session always interprets; both ways of running
are held to the same behaviour. `exit` or ctrl-D leaves. Lines can come from a
pipe as well.

## Stopping a program to look at it

In [the VS Code extension](../../editor/vscode), open a `.code` file, click left of a
line number to put a breakpoint there, and press F5. The program runs to that
line and stops, with the names seen there and what they hold, the particle the
handler was given, and the `send`s that led to it. From there it goes on one
statement at a time: over a `send … to this`, or into the handler that answers
it. A `send` to a module is one step, and shows what was sent and what came
back.

A breakpoint can have a condition, any value a program can write (`n > 10`),
and any value can be asked for while it is stopped. It also stops at the error
that ends a program, and, if you tick it, wherever a handler fails.

The program is interpreted, as `code run` does it. The debugger is
`code-lsp --debug-adapter`, which speaks the Debug Adapter Protocol, so other
editors can use it too.

## Tests

`code test` runs every `*.code` file under `./tests`, interpreted and built, and reports it.
There is nothing to declare and no framework to learn: a fixture passes by
running to the end, and a fixture whose file name starts with `fail_` passes
by *not* getting there.

A failure nobody takes is lost when a program runs, and nothing is printed (see
[Errors](errors.md#the-programs-exception--)). `code test` counts every one. Any
other way to run a program does too with `CODE_TEST=1`: the failure is printed
and the program ends with a non-zero status.

```text
$ cdlvsm code test
ok    tests/loops.code
ok    tests/fail_type_mismatch.code
FAIL  tests/handlers.code
      interpreted:
        error: assertion failed
         --> tests/handlers.code:12:1
          |
       12 | assert reply.text = "hi"
          | ^
      compiled:
        error: assertion failed
         --> tests/handlers.code:12:1
          |
       12 | assert reply.text = "hi"
          | ^

2 passed, 1 failed
```

That is the same convention this repository's own suite runs on, and it works
because `assert` is already the language's way of saying what should hold — a
test is just a program, so a runner only has to say which programs stopped.

A fixture may link one file of a larger program. Handlers that file tells and
the fixture does not link are then no error before the run; a `send` that comes
to one as it runs fails, since nobody answers it, so a fixture that goes there
writes a stand-in for it. The fixture stands for everything that is not there:
a name the file sends to, and that nothing here is linked by, is the fixture
itself. What the fixture sends itself is still checked, and so is
every `send` when the program itself is run or built.

Each fixture runs twice: interpreted, and built and run with
`CODE_CHECK_LEAKS` on. It passes only when both runs do what its name says,
so a difference between the two modes, or a built program that ends still
owning memory, fails the test even when every `assert` holds.

A path may be a directory (walked for `*.code`) or a single fixture. `link`
resolves relative to the file doing the linking, so a fixture under `tests/`
reaches a module or another source file by its own relative path, wherever
you run from.

## One canonical layout

`code format` gives `.code` source a single layout the way `cargo fmt` does
for the Rust half of this repo, and the same CI step enforces it. Editors get
it through [`crates/code-lsp`](../../crates/code-lsp), which serves the identical
function over `textDocument/formatting`.

It formats the **token stream**, never the AST — which is not an
implementation detail but the reason it is safe to run on your files. The AST
is desugared by design: comments are gone by the time it exists, `n += 1` has
become `n = n + 1`, `Timestamp {}` has become an object literal, and `1.50`
has become an `f64`. A formatter built on it would silently rewrite all four.
Working from tokens, every piece of output is a slice of the input, so
literals keep their spelling and comments survive verbatim.

Hard line breaks stay yours. There is no maximum width and no re-flow: a
`{ x = 1 }` written inline stays inline, and a multi-line array stays
multi-line. What gets normalized is indentation, spacing between tokens, and
runs of blank lines.

Three properties are checked over every fixture in
[`tests/`](../../tests), in [`tests/format_fixtures.rs`](../../tests/format_fixtures.rs):
the token stream is identical before and after (so the meaning cannot have
changed), every comment survives in order, and formatting twice is the same
as formatting once.

A file that does not parse is reported and left alone, never half-rewritten.

## A page of the handlers

`code doc [path]` writes `doc.html` (`-o` names another file, `-o -` prints
it): every handler of a project and of the `.code` modules it links, in source
order, with the fields it takes, what it answers and the comment lines right
above it. An empty comment line starts a paragraph, `` `backticks` `` are code,
and a paragraph indented by two spaces keeps its lines. The same source gives
the same bytes.

`code handlers [path]` says the same as JSON, for a program or an AI to read:
the comment is the handler's `comment`, and is left out where there is none.

Handed a module's `module.json` instead, it writes the module's page. The
site's own module pages are made so, from the newest release.
