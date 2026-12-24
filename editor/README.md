# Code in an editor

| Editor | What it takes |
| --- | --- |
| Visual Studio Code | [the extension](vscode/README.md), nothing else |
| [Neovim](#neovim) | a few lines in `init.lua` |
| [Helix](#helix) | a few lines in `languages.toml`, and one file |
| [Zed](#zed) | the extension in [`zed/`](zed) |

The last three colour a file with a tree-sitter grammar,
[`tree-sitter-code/`](tree-sitter-code), and get everything else from Code's
language server, `code-lsp`: errors as you type, completion, what a name is,
jumping to where it is defined, renaming, formatting. Any other editor that
speaks the Language Server Protocol can start it too: no arguments, over
standard input and output.

`code-lsp --debug-adapter` is the debugger, in the Debug Adapter Protocol, over
the same streams.

## The language server

`code-lsp` is in Code's release archive, beside the command itself, from the
release after 2.41 on. Installed with `cdlvsm`, put it on the `PATH` once; it
is upgraded with Code from then on:

```sh
ln -s ~/.local/share/cdlvsm/packages/code/current/code-lsp ~/.local/bin/
```

Or from a checkout: `cargo install --path crates/code-lsp`.

## Neovim

0.11 or newer, with [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter)
(its `main` branch). In `init.lua`:

```lua
vim.filetype.add { extension = { code = 'code' } }

vim.api.nvim_create_autocmd('User', {
  pattern = 'TSUpdate',
  callback = function()
    require('nvim-treesitter.parsers').code = {
      install_info = {
        url = 'https://github.com/codelovesme/code',
        location = 'editor/tree-sitter-code',
        queries = 'editor/tree-sitter-code/queries',
      },
    }
  end,
})

vim.api.nvim_create_autocmd('FileType', {
  pattern = 'code',
  callback = function()
    vim.bo.commentstring = '| %s'
    vim.treesitter.start()
  end,
})

vim.lsp.config('code', {
  cmd = { 'code-lsp' },
  filetypes = { 'code' },
  root_markers = { 'main.code', '.git' },
})
vim.lsp.enable('code')
```

Then once, `:TSInstall code`. It needs the `tree-sitter` command and a C
compiler, as any grammar does.

To debug, with [nvim-dap](https://github.com/mfussenegger/nvim-dap):

```lua
local dap = require('dap')
dap.adapters.code = { type = 'executable', command = 'code-lsp', args = { '--debug-adapter' } }
dap.configurations.code = {
  { type = 'code', request = 'launch', name = 'This file', program = '${file}' },
}
```

What a configuration may say is in [the VS Code extension's notes](vscode/README.md#debugging);
the program's own words follow `--debug-adapter`.

## Helix

In `~/.config/helix/languages.toml`:

```toml
[[language]]
name = "code"
scope = "source.code"
file-types = ["code"]
roots = ["main.code"]
comment-token = "|"
indent = { tab-width = 4, unit = "    " }
language-servers = ["code-lsp"]

[language-server.code-lsp]
command = "code-lsp"

[[grammar]]
name = "code"
source = { git = "https://github.com/codelovesme/code", rev = "47deae54cb2eb7969dfa104132c756a30841b5a2", subpath = "editor/tree-sitter-code" }
```

Then the colours, and the grammar:

```sh
cd ~/.config/helix
mkdir -p runtime/grammars runtime/queries/code
curl -sSfo runtime/queries/code/highlights.scm https://raw.githubusercontent.com/codelovesme/code/main/editor/helix/highlights.scm
hx --grammar fetch
hx --grammar build
```

Those two fetch and build every grammar Helix knows. For this one alone, put
`use-grammars = { only = ["code"] }` at the top of `languages.toml` while they
run. `hx --health code` says whether all is in place.

## Zed

From a checkout of this repository, for now: open the command palette, choose
*zed: install dev extension*, and pick the folder `editor/zed`. Zed compiles it
with Rust from [rustup](https://rustup.rs).

`code-lsp` is found on the `PATH`; another one is named in the settings:

```json
{ "lsp": { "code-lsp": { "binary": { "path": "/path/to/code-lsp" } } } }
```
