# Versions

`code --version` prints two numbers:

```text
Code v3.2.1 (language 1.0)
```

The second is the **language**: what a program means. The first is the
**release**: which build this is, of the language, the tools and the modules
together. Everything published carries the release's number, so a module and a
`code` with the same number belong together.

This reference describes language 1.0. A construct that came later says so
where it is described: "since 1.1".

## What each number says

| Language | Moves when |
|---|---|
| the first, **1**.0 | a program that ran may stop running, or mean something else |
| the second, 1.**1** | something was added; every program still runs and means the same |

| Release | Moves when | What it asks of you |
|---|---|---|
| the first, **3**.0.0 | something that existed breaks: the language's first number moved, or a module's handler or a command went away or changed meaning | read the notes first; something may need changing |
| the second, 3.**1**.0 | something was added: a module, a handler, a command, a construct | nothing; what you have works as it did |
| the third, 3.0.**1** | nothing was added: fixes, speed, documentation | nothing |

The language moving always moves the release. The release moves without the
language far more often:

| Release | Language | What happened |
|---|---|---|
| 3.0.0 | 1.0 | the first stable release |
| 3.0.1 | 1.0 | a fix |
| 3.1.0 | 1.0 | a module gained a handler |
| 3.2.0 | 1.1 | the language gained a construct |
| 4.0.0 | 1.1 | a module's handler was removed |
| 5.0.0 | 2.0 | the language changed in a way that breaks programs |

The numbers after 3.0.0 are examples.

## The promise

From release 3.0.0:

- **The language.** A program that runs on one release of language 1.x runs,
  and means the same, on every later release of language 1.x.
- **Modules and tools.** Within one first number of the release, no module,
  handler or command is removed, and none changes its meaning. They are only
  added to.

A word added to the language is read as one only where no name could stand
before it, as `pass`, `type` and `of` are today. A program that already calls
something by that name goes on running, and means the same.

Outside it is a program that depends on a bug, on something that contradicts
this reference. Fixing the bug may break that program, and the release's notes
say so.

The programs under [`tests/`](https://github.com/codelovesme/code/tree/main/tests)
are what the promise is held to: a release may add one, and may not edit one
(`scripts/promise.py`, on every change). A module of your own is checked
against one more number, `CODE_ABI_VERSION`, which says whether it can be
loaded at all: see [Writing a module](writing-modules.md).

## Moving to a new release

The [release's notes](https://github.com/codelovesme/code/releases) open with
what happened to the language. Then:

<!-- upgrade-steps: .github/workflows/install-check.yml runs this block as written -->
```sh
cdlvsm upgrade code        # the new Code
cd my-project
cdlvsm code upgrade        # the project's modules, from the same release
cdlvsm code test           # it still does what it did
cdlvsm code build --release
```
<!-- /upgrade-steps -->

`cdlvsm code --version` shows the release you are on now, and
`cdlvsm code list` the modules' versions, which are the same. Commit the
changed `.code/lock.json`: whoever clones the project gets those modules with
`cdlvsm code install`.

A program you already built goes on running as it is. A module from too old a release is refused, and the error says
`code upgrade`. A module installed by its URL is fetched from that URL again,
so its author has to have published one for this release.
