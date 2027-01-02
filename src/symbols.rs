// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The characters of the language a keyboard may not have, and what is typed
//! for them. A file holds the characters: an editor puts them in as they are
//! typed (ours for VS Code by `editor/vscode/src/symbols.js`, the same list;
//! the playground by this one, through the `syntax` module), and `code format`
//! does in a file written anywhere else.

/// What is typed, and what is written for it. None of the first is anything in
/// a program otherwise, so a program that parses has none.
pub const SYMBOLS: &[(&str, char)] = &[
    ("!=", '≠'),
    ("<=", '≤'),
    (">=", '≥'),
    ("==", '='),
    ("...", '…'),
    ("\\in", '∈'),
    ("\\notin", '∉'),
    ("\\union", '∪'),
];

/// How to get `symbol`, for the message about what was typed instead.
pub fn how(typed: &str, symbol: char) -> String {
    format!("write '{symbol}', which `code format` and the editor put where '{typed}' is typed")
}

/// What the end of `line`, a line's text up to the cursor, was typed for, or
/// `None`. Nothing in a text or a comment is typed for anything.
pub fn typed(line: &str) -> Option<(&'static str, char)> {
    let found = SYMBOLS.iter().find(|(typed, _)| line.ends_with(typed))?;
    let (mut text, mut chars) = (false, line.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' if text => drop(chars.next()),
            '"' => text = !text,
            '|' if !text => return None,
            _ => {}
        }
    }
    (!text).then_some(*found)
}

/// `source` with every typed form outside its texts and comments written as
/// its character, and, for each character of that, where it was in `source`.
/// `None` when there is none.
pub fn written(source: &str) -> Option<(String, Vec<u32>)> {
    let chars: Vec<char> = source.chars().collect();
    let typed: Vec<(Vec<char>, char)> = SYMBOLS
        .iter()
        .map(|(typed, symbol)| (typed.chars().collect(), *symbol))
        .collect();
    let mut out = String::with_capacity(source.len());
    let mut from = Vec::with_capacity(chars.len() + 1);
    let mut found = false;
    let mut at = 0;
    let (mut text, mut comment) = (false, false);
    while at < chars.len() {
        let c = chars[at];
        let mut width = 1;
        let mut symbol = c;
        if comment {
            comment = c != '\n';
        } else if text {
            if c == '\\' && at + 1 < chars.len() {
                out.push(c);
                from.push(at as u32);
                at += 1;
                symbol = chars[at];
            } else {
                text = c != '"';
            }
        } else if c == '"' {
            text = true;
        } else if c == '|' {
            comment = true;
        } else if c == '=' && chars.get(at + 1) == Some(&'>') {
            // A handler's arrow, whatever comes after it.
            out.push(c);
            from.push(at as u32);
            at += 1;
            symbol = '>';
        } else if let Some((typed, to)) = typed.iter().find(|(typed, _)| {
            chars[at..].starts_with(typed)
                // `\in` is not the start of another word.
                && !(typed[0] == '\\'
                    && chars.get(at + typed.len()).is_some_and(|c| c.is_alphanumeric()))
        }) {
            (width, symbol, found) = (typed.len(), *to, true);
        }
        out.push(symbol);
        from.push(at as u32);
        at += width;
    }
    from.push(chars.len() as u32);
    found.then_some((out, from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_is_what_the_line_ends_with_outside_texts_and_comments() {
        assert_eq!(typed("if a !="), Some(("!=", '≠')));
        assert_eq!(typed("a \\notin"), Some(("\\notin", '∉')));
        assert_eq!(typed("say \"a \\\" b\" <="), Some(("<=", '≤')));
        for nothing in [
            "",
            "a =",
            "a != ",
            "\"a !=",
            "\"a \\\" !=",
            "| a !=",
            "x = 1 | a !=",
        ] {
            assert_eq!(typed(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn what_is_typed_becomes_what_is_written() {
        for (typed, wanted) in [
            ("a != b", "a ≠ b"),
            ("if a <= b and b >= c", "if a ≤ b and b ≥ c"),
            ("x = a == b", "x = a = b"),
            ("x \\in Number \\union Null", "x ∈ Number ∪ Null"),
            ("x \\notin { a \\in Number, ... }", "x ∉ { a ∈ Number, … }"),
            ("H { a ∈ Number } =>\n    x = 1", ""),
            ("s = \"a != b\\\" <= \" | c != d", ""),
            ("\\inner", ""),
        ] {
            let got = written(typed).map(|(text, _)| text);
            let wanted = (!wanted.is_empty()).then(|| wanted.to_string());
            assert_eq!(got, wanted, "{typed}");
        }
    }

    #[test]
    fn a_place_is_kept() {
        let (text, from) = written("é != b <= c").unwrap();
        assert_eq!(text, "é ≠ b ≤ c");
        let places: String = from[..from.len() - 1]
            .iter()
            .map(|at| "é != b <= c".chars().nth(*at as usize).unwrap())
            .collect();
        assert_eq!(places, "é ! b < c");
    }

    /// The editor's list is this one, and the language reads every character
    /// on it.
    #[test]
    fn the_editor_has_the_same_list() {
        let editor = include_str!("../editor/vscode/src/symbols.js");
        let listed: Vec<&str> = editor
            .lines()
            .filter(|line| line.trim_start().starts_with("[\""))
            .map(str::trim)
            .collect();
        let ours: Vec<String> = SYMBOLS
            .iter()
            .map(|(typed, symbol)| format!("[{typed:?}, \"{symbol}\"],"))
            .collect();
        assert_eq!(listed, ours);
        for (typed, symbol) in SYMBOLS {
            assert!(crate::lexer::tokenize(&symbol.to_string()).is_ok());
            let program = format!("x = a {typed} b\n");
            let read = crate::lexer::tokenize(&program)
                .and_then(|lexed| crate::parser::parse(&lexed).map(|_| ()));
            assert!(read.is_err(), "{typed} is something already");
        }
    }
}
