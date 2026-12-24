// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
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
//! Both backends turn a failing statement's offset into text through `Source`,
//! and only once it has failed (the interpreter) or while building (codegen).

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
/// codegen bakes one of these into the binary for every statement whose
/// failure can end the program, and points `code_location` at it on the way
/// out of a failed one; `runtime.c`'s `code_abort_failure` joins the two back together in exactly
/// the order `render` would have. `tests/message_parity.rs` compares the
/// whole of both backends' stderr, which is what keeps that true.
pub fn location_block(source: &str, file: &str, at: u32) -> String {
    Lines::new(source).block(file, at)
}

/// The line and the column of char `offset` in `source`, both counted from 1.
pub fn line_col(source: &str, offset: u32) -> (usize, usize) {
    let chars: Vec<char> = source.chars().collect();
    let at = (offset as usize).min(chars.len());
    let mut line = 1;
    let mut column = 1;
    for &character in &chars[..at] {
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

/// Where each line of a source starts, found in one walk of the text, so
/// that locating many offsets in it (codegen bakes one block per top-level
/// statement) costs a binary search each rather than a walk of everything
/// before it: that walk made building a 40,000-line program take 39 s, all
/// but a second of it here.
#[derive(Debug)]
pub struct Lines<S> {
    source: S,
    /// One `(char offset, byte offset)` pair per line, in order.
    starts: Vec<(usize, usize)>,
    chars: usize,
}

impl<S: AsRef<str>> Lines<S> {
    pub fn new(source: S) -> Self {
        let mut starts = vec![(0, 0)];
        let mut chars = 0;
        for (byte, c) in source.as_ref().char_indices() {
            chars += 1;
            if c == '\n' {
                starts.push((chars, byte + 1));
            }
        }
        Lines {
            source,
            starts,
            chars,
        }
    }

    /// The line and column of char offset `at`, both counted from 1, and the
    /// text of that line.
    fn find(&self, at: u32) -> (usize, usize, &str) {
        // Clamped rather than trusted: an offset one past the end is normal
        // (the synthetic `Eof` token points there), and it should render as
        // the last column rather than panic.
        let at = (at as usize).min(self.chars);
        // The last line starting at or before `at` (a newline *at* `at`
        // ends that line, so it still counts as part of it).
        let index = self.starts.partition_point(|&(c, _)| c <= at) - 1;
        let (line_start, byte_start) = self.starts[index];
        let rest = &self.source.as_ref()[byte_start..];
        let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
        (index + 1, at - line_start + 1, line)
    }

    /// The line and the column of char offset `at`, both counted from 1.
    pub fn line_col(&self, at: u32) -> (usize, usize) {
        let (line, column, _) = self.find(at);
        (line, column)
    }

    /// The `--> file:line:col` block for char offset `at`.
    pub fn block(&self, file: &str, at: u32) -> String {
        let (line_no, col, line) = self.find(at);

        // The gutter is as wide as the line number, so the `|` rules line up
        // whether the error is on line 3 or line 1042.
        let num = line_no.to_string();
        let pad = " ".repeat(num.len());
        let caret = " ".repeat(col - 1);

        format!("{pad}--> {file}:{line_no}:{col}\n{pad} |\n{num} | {line}\n{pad} | {caret}^")
    }
}

/// One file of a running program, ready to say where in it an offset is. The
/// walk that finds its lines happens the first time something fails there.
#[derive(Debug)]
pub struct Source {
    origin: Origin,
    lines: std::cell::OnceCell<Lines<std::sync::Arc<str>>>,
}

impl Source {
    pub fn new(origin: &Origin) -> Self {
        Source {
            origin: origin.clone(),
            lines: std::cell::OnceCell::new(),
        }
    }

    fn lines(&self) -> &Lines<std::sync::Arc<str>> {
        self.lines
            .get_or_init(|| Lines::new(self.origin.source.clone()))
    }

    /// What follows the message when a failure ends the program.
    pub fn block(&self, at: u32) -> String {
        self.lines().block(&self.origin.file, at)
    }

    /// The file's name as messages show it, and its text.
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// The line and the column of char offset `at`, both counted from 1.
    pub fn line_col(&self, at: u32) -> (usize, usize) {
        self.lines().line_col(at)
    }

    /// `file:line:col`, the `at` of a handler's `Exception`. The value may
    /// travel further than the program does (a server's answer, a page's
    /// report), so it carries no source line, and a file outside the working
    /// directory gives its name alone, not the folders of the machine that
    /// built it.
    pub fn position(&self, at: u32) -> String {
        let (line, col, _) = self.lines().find(at);
        let file = std::path::Path::new(&self.origin.file);
        let file = match file.file_name().filter(|_| file.is_absolute()) {
            Some(name) => name.to_string_lossy(),
            None => self.origin.file.as_str().into(),
        };
        format!("{file}:{line}:{col}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_never_names_folders_outside_the_working_directory() {
        let position = |file: &str| {
            Source::new(&Origin {
                file: file.to_string(),
                source: "a = 1\nb = 2\n".into(),
            })
            .position(6)
        };
        assert_eq!(position("src/main.code"), "src/main.code:2:1");
        let outside = std::env::temp_dir().join("lib").join("m.code");
        assert_eq!(position(&outside.to_string_lossy()), "m.code:2:1");
    }

    /// Every offset of a text with multi-byte characters, an empty line and
    /// a trailing newline lands on the line and column a reader would count.
    #[test]
    fn every_offset_finds_its_line_and_column() {
        let src = "aé\n\nbç d\n";
        let expected = [
            (1, 1),
            (1, 2),
            (1, 3), // a é \n
            (2, 1), // \n
            (3, 1),
            (3, 2),
            (3, 3),
            (3, 4),
            (3, 5), // b ç space d \n
            (4, 1), // one past the end
        ];
        let lines = Lines::new(src);
        for (at, (line, col)) in expected.into_iter().enumerate() {
            let block = lines.block("f", at as u32);
            assert!(
                block.contains(&format!("--> f:{line}:{col}\n")),
                "offset {at}: {block}"
            );
        }
        assert!(lines.block("f", 99).contains("--> f:4:1\n"), "clamped");
    }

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
