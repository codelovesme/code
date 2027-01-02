# Installing Code

Pick your system: [Linux](#linux), [macOS](#macos) or [Windows](#windows). It
takes two steps: first [cdlvsm](https://codelovesme.github.io/cdlvsm/), our package
manager, and with it Code.

## Linux

For x86_64 and ARM64. First cdlvsm, which goes under `~/.local`:

<!-- first-steps: .github/workflows/install-check.yml runs the `sh` blocks between these marks as written -->
```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh
```

Then, in a new terminal, which knows `cdlvsm`, the newest Code:

```sh
cdlvsm install code
```
<!-- /first-steps -->

## macOS

For Apple silicon. First cdlvsm:

```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh
```

Then, in a new terminal, Code:

```sh
cdlvsm install code
```

## Windows

For x86_64 and ARM64. First cdlvsm, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.ps1 | iex
```

Then Code:

```powershell
cdlvsm install code
```

`code run` needs nothing else;
`code build` links with Visual C++, so it needs the C++ build tools of Visual
Studio. Every module is there for Windows except `pty` and `tty`, which are
for Unix terminals.

## First program

On Linux and macOS:

<!-- first-steps -->
```sh
cdlvsm code init hello
cd hello
cdlvsm code install console
cat > main.code <<'CODE'
link "console" as term
emit Print { value = "Hello, Code!" } to term
CODE
cdlvsm code run
cdlvsm code build --release
./build/hello
```
<!-- /first-steps -->

`run` and the built program each print `Hello, Code!`. Native compilation needs a
system C compiler (`cc`); downloading needs `curl`.

## The command's name

Every command of the language is `cdlvsm code …`: `cdlvsm code run`,
`cdlvsm code build`. Visual Studio Code calls its command `code` too, and that
one is left alone. Where the text of this reference says `code run`, it is
short for `cdlvsm code run`.

Two shorter names do the same: `cdlvsm-code`, for a script or an editor that
wants one word, and `code` itself after `cdlvsm install code --link`.

For Visual Studio Code there is [an extension](../../editor/vscode/README.md); for
Neovim, Helix and Zed, [a few lines of setup](../../editor/README.md).

## A new release

`cdlvsm upgrade code` brings the new Code, and `cdlvsm code upgrade`, in a
project, its modules: see
[Moving to a new release](versions.md#moving-to-a-new-release).

## By hand

Each [release](https://github.com/codelovesme/code/releases) has a tarball per
platform, `code-<version>-<platform>.tar.gz`. Keep the extracted `code` launcher
and `code-driver` together. This reference describes the source on `main`,
which can be ahead of the newest release.

## Checking a download

For every release after v3.0.1, GitHub signs a statement for each package and
module: which workflow of this repository built it, and from which commit.
With [GitHub's command](https://cli.github.com), 2.49 or later:

```sh
gh attestation verify code-<version>-<platform>.tar.gz --repo codelovesme/code
```

A file that was changed, or that someone else built, does not pass.

`code install` checks each module against the sum in the release's own list,
and your `.code/lock.json` keeps that sum: a module that changed later is not
installed.

## Build from source

You need Rust and LLVM 17:

```sh
cargo build --release --workspace # target/release/code-launcher + code
cargo test --workspace       # runs every tests/*.code fixture in both modes
```
