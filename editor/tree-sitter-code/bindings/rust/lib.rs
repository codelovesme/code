// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The grammar, for a Rust program that reads Code with tree-sitter.

use tree_sitter_language::LanguageFn;

extern "C" {
    fn tree_sitter_code() -> *const ();
}

/// Give it to `tree_sitter::Parser::set_language` as `LANGUAGE.into()`.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_code) };

pub const HIGHLIGHTS_QUERY: &str = include_str!("../../queries/highlights.scm");
