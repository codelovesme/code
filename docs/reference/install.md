# Installing Code

Pick your system: [Linux](#linux), [macOS](#macos) or [Windows](#windows). Each
installs [cdlvsm](https://github.com/codelovesme/cdlvsm), the small tool that
installs and upgrades Code, and then Code itself.

## Linux

For x86_64 and ARM64. One line installs the newest release, all under
`~/.local`:

<!-- first-steps: .github/workflows/install-check.yml runs the `sh` blocks between these marks as written -->
```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh && ~/.local/bin/cdlvsm install code
```
<!-- /first-steps -->

## macOS

For Apple silicon. In the terminal:

```sh
curl -sSf https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.sh | sh && CDLVSM_CODE_VERSION=v3.0.0 ~/.local/bin/cdlvsm install code
```

The line names a version because packages for macOS and Windows come with every
minor release, while the small ones after it can be for Linux only. The newest
is v3.0.0.

## Windows

For x86_64 and ARM64. In PowerShell:

```powershell
irm https://raw.githubusercontent.com/codelovesme/cdlvsm/main/install.ps1 | iex
$env:CDLVSM_CODE_VERSION = 'v3.0.0'
& "$env:LOCALAPPDATA\cdlvsm\bin\cdlvsm.exe" install code
```

A new terminal then has `cdlvsm-code`. `code run` needs nothing else;
`code build` links with Visual C++, so it needs the C++ build tools of Visual
Studio. Every module is there for Windows except `pty` and `tty`, which are
for Unix terminals.

## First program

On Linux and macOS:

<!-- first-steps -->
```sh
~/.local/bin/cdlvsm-code init hello
cd hello
~/.local/bin/cdlvsm-code install console
cat > main.code <<'CODE'
link "console" as term
send Print { value = "Hello, Code!" } to term
CODE
~/.local/bin/cdlvsm-code run
~/.local/bin/cdlvsm-code build --release
./build/hello
```
<!-- /first-steps -->

`run` and the built program each print `Hello, Code!`. Native compilation needs a
system C compiler (`cc`); downloading needs `curl`.

## The command's name

Visual Studio Code also calls its command `code`, so the language is installed
as **`cdlvsm-code`** and leaves your editor's command alone. If `~/.local/bin`
is on your `PATH`, `cdlvsm-code` is enough; the installer says so when it is
not. `cdlvsm install code --link` adds the bare name `code` as well. In the
reference commands below, `code` means the language.

For Visual Studio Code there is [an extension](../../editor/vscode/README.md); for
Neovim, Helix and Zed, [a few lines of setup](../../editor/README.md).

## A new release

`cdlvsm upgrade code` brings the new Code, and `cdlvsm-code upgrade`, in a
project, its modules: see
[Moving to a new release](versions.md#moving-to-a-new-release).

## By hand

Each [release](https://github.com/codelovesme/code/releases) has a tarball per
platform, `code-<version>-<platform>.tar.gz`. Keep the extracted `code` launcher
and `code-driver` together. This reference describes the source on `main`,
which can be ahead of the newest release.

## Checking a download

From v3.0.0 on, GitHub signs a statement for every package and module of a
release: which workflow of this repository built it, and from which commit.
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
