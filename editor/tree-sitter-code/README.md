# Code for tree-sitter

What [Neovim, Helix and Zed](../README.md) read a `.code` file with.

- `grammar.js` follows the language's lexer and parser rule by rule;
  `src/scanner.c` decides what the end of a line means, which depends on the
  line after it.
- `queries/highlights.scm` says what each word is.
- `src/parser.c`, `src/grammar.json`, `src/node-types.json` and
  `src/tree_sitter/` are written by `tree-sitter generate`. They are kept here
  because an editor builds them.

After a change to `grammar.js`:

```
npx tree-sitter-cli@0.27.3 generate
cargo test -p tree-sitter-code
```

The tests hold the grammar to the language's own parser over every program in
`tests/`: what Code reads, it reads, and what Code refuses while reading, it
refuses. That goes for each program with one token taken out or doubled too.
What is refused for its meaning, a `break` outside a loop, is Code's alone to
say; `tests/corpus.rs` lists those.
