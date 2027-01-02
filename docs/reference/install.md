# Installing Code

Pick your system: [Linux](#linux), [macOS](#macos) or [Windows](#windows). Each
installs [cdlvsm](https://github.com/codelovesme/cdlvsm), the small tool that
installs and upgrades Code, and then Code itself.

## Linux

For x86_64 and ARM64. One line installs the newest release, all under
`~/.local`:

<!-- first-steps: .github/workflows/install-check.yml runs the `sh` blocks between these marks as written -->
```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh -s code
```
<!-- /first-steps -->

## macOS

For Apple silicon. In the terminal:

```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh -s code
```

## Windows

For x86_64 and ARM64. In PowerShell:

```powershell
irm https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.ps1 | iex
cdlvsm install code
```

`code run` needs nothing else;
`code build` links with Visual C++, so it needs the C++ build tools of Visual
Studio. Every module is there for Windows except `pty` and `tty`, which are
for Unix terminals.

## First program

In a new terminal, which knows `cdlvsm`, on Linux and macOS:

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
