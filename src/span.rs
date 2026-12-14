//! Source locations for error messages.
//!
//! Deliberately confined to one boundary: `Located` is produced by `lexer`
//! and `parser`, and consumed by `loader`, which is the only place holding
//! both a module's source text and its name. Everything downstream — the
//! interpreter, codegen, `runtime.c` — keeps plain `String` errors and never
//! learns that offsets exist, so parse-error locations are three files wide
//! and can be changed or removed without touching the language itself.
//!
//! Runtime errors reach the same `render` by a second, equally narrow route
//! (shipped 2026-08-27). `Origin` carries the source text and name for the
//! parsed module whose offsets are being rendered. The entry `Program` owns
//! the entry origin, while linked source modules carry theirs on `Stmt::Import`.
//! The interpreter's top-level loop is the one place that renders runtime
//! errors with the entry origin.

/// An error that may know where in its source it happened.
///
/// `at` is a **char** offset, not a byte one: the lexer indexes source as
/// `Vec<char>`, so a multi-byte operator (`≠`, `≤`, `≥`) earlier on the line
/// doesn't skew the column that `render` reports.
#[derive(Debug, Clone)]
pub struct Located {
    pub at: Option<u32>,
    pub msg: String,
}

impl Located {
    pub fn at(offset: usize, msg: impl Into<String>) -> Self {
        Located {
            at: Some(offset as u32),
            msg: msg.into(),
        }
    }
}

/// The source a parsed module's offsets index into, carried so that a
/// *runtime* or static-checker diagnostic — which may happen long after the
/// tokens are gone — can still be rendered against the text it came from.
///
/// The entry module owns its origin on `Program`; a linked module's statements
/// are folded into a `Stmt::Import` body by the loader, which carries the
/// linked module's origin alongside them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// The name to print, already run through `loader::display_path`.
    pub file: String,
    /// Shared rather than owned: diagnostics, suggestions and every
    /// `Stmt::Import` keep a copy of their origin, and copying the text
    /// itself made checking a file quadratic in its handlers.
    pub source: std::sync::Arc<str>,
}

/// Lets `?` lift a plain `String` error into a position-less `Located`, so a
/// site with nothing useful to point at doesn't have to say so explicitly.
impl From<String> for Located {
    fn from(msg: String) -> Self {
        Located { at: None, msg }
    }
}

/// Renders a message as a rustc-style block pointing into `source`:
///
/// ```text
/// expected an expression, found Star
///  --> demo.code:2:9
///   |
/// 2 | let b = *
///   |         ^
/// ```
///
/// The caller prefixes `error: ` (see `main.rs`), matching how a bare
/// message is printed today. With no offset, the message is returned
/// unchanged — an unlocated error still reads exactly as it did before.
pub fn render(source: &str, file: &str, at: Option<u32>, msg: &str) -> String {
    let Some(at) = at else {
        return msg.to_string();
    };
    format!("{msg}\n{}", location_block(source, file, at))
}

/// Everything `render` puts *after* the message — the `--> file:line:col`
/// arrow, the rule, the source line and the caret.
///
/// Split out (2026-08-28) so `code build` can have locations too. The
/// compiled backend cannot call `render`: the message is only known once the
/// program is running, while the location is fixed at compile time. So
/// codegen bakes one of these per top-level statement into the binary and
/// stores a pointer to the current one before each statement runs;
/// `runtime.c`'s `code_abort_failure` joins the two back together in exactly
/// the order `render` would have. `tests/message_parity.rs` compares the
/// whole of both backends' stderr, which is what keeps that true.
pub fn location_block(source: &str, file: &str, at: u32) -> String {
    let chars: Vec<char> = source.chars().collect();
    // Clamped rather than trusted: an offset one past the end is normal (the
    // synthetic `Eof` token points there), and it should render as the last
    // column rather than panic.
    let at = (at as usize).min(chars.len());

    let mut line_start = 0;
    let mut line_no = 1;
    for (i, &c) in chars.iter().enumerate() {
        if i >= at {
            break;
        }
        if c == '\n' {
            line_start = i + 1;
            line_no += 1;
        }
    }
    let line_end = chars[line_start..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(chars.len(), |p| line_start + p);

    let line: String = chars[line_start..line_end].iter().collect();
    let col = at - line_start + 1;

    // The gutter is as wide as the line number, so the `|` rules line up
    // whether the error is on line 3 or line 1042.
    let num = line_no.to_string();
    let pad = " ".repeat(num.len());
    let caret = " ".repeat(col - 1);

    format!("{pad}--> {file}:{line_no}:{col}\n{pad} |\n{num} | {line}\n{pad} | {caret}^")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_at_the_offending_column() {
        let src = "a = 1\nb = *\n";
        // The `*` is at char offset 10.
        let out = render(src, "demo.code", Some(10), "expected an expression");
        assert_eq!(
            out,
            "expected an expression\n --> demo.code:2:5\n  |\n2 | b = *\n  |     ^"
        );
    }

    /// A multi-byte operator before the error must not push the caret out of
    /// alignment — the whole reason offsets are counted in chars.
    #[test]
    fn multibyte_operators_do_not_skew_the_column() {
        let src = "assert 1 ≠ 2 *\n";
        let star = src.chars().position(|c| c == '*').unwrap() as u32;
        let out = render(src, "d.code", Some(star), "boom");
        assert!(out.contains(":1:14"), "{out}");
        // The caret lands under the `*` in the echoed source line — compared
        // by position in the rendered output rather than a hand-counted
        // string, so this stays honest if the gutter format changes.
        let lines: Vec<&str> = out.lines().collect();
        let (source_line, caret_line) = (lines[lines.len() - 2], lines[lines.len() - 1]);
        assert_eq!(
            caret_line.find('^'),
            source_line.chars().position(|c| c == '*'),
            "caret under `*`\n{out}"
        );
    }

    #[test]
    fn no_offset_leaves_the_message_alone() {
        assert_eq!(render("x", "f.code", None, "plain"), "plain");
    }
}
