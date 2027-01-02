// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
use crate::span::Located;

/// One piece of an interpolated string, in source order: either literal text
/// (already unescaped) or a variable to splice in.
///
/// `Var` carries a name and the fields read from it, so `"$user.name"` is the
/// name and not the object followed by the text ".name". It used to be the
/// second thing, silently: `$many.value` rendered the whole of `many` and
/// then four literal characters, with nothing said. A reader writing
/// `$user.name` means the field, every time.
#[derive(Debug, Clone, PartialEq)]
pub enum StringPart {
    Lit(String),
    Var { name: String, steps: Vec<Step> },
}

/// What a text reads on from a name: `.field`, `[0]`, `[i]`.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Field(String),
    At(f64),
    /// The variable that says which.
    AtName(String),
}

impl StringPart {
    /// Whether it reads the variable `wanted`.
    pub fn reads(&self, wanted: &str) -> bool {
        self.names().any(|name| name == wanted)
    }

    /// The variables it reads.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let (name, steps) = match self {
            StringPart::Lit(_) => (None, &[][..]),
            StringPart::Var { name, steps } => (Some(name.as_str()), &steps[..]),
        };
        name.into_iter()
            .chain(steps.iter().filter_map(|step| match step {
                Step::AtName(name) if name != "length" => Some(name.as_str()),
                _ => None,
            }))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Ident(String),
    Number(f64),
    Str(String),
    /// A double-quoted string that contained at least one `$name`. Splitting
    /// happens here rather than in the parser because the quote-scanning loop
    /// already owns string internals — escapes included. A string with no `$`
    /// stays a plain `Str`, so every existing use site (a `link` path, an
    /// object key) keeps rejecting interpolation for free.
    InterpStr(Vec<StringPart>),
    True,
    False,
    Null,
    /// `=` — both the assignment separator in a `let`/reassignment statement
    /// *and* the equality operator inside an expression. Not ambiguous: a
    /// statement's `[let] IDENT =` prefix is consumed before expression
    /// parsing ever starts, and no statement begins with a bare expression,
    /// so every `=` the expression grammar sees is an equality.
    Equals,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    LParen,
    RParen,
    Colon,
    Comma,
    Dot,
    Plus,
    /// `+=` — only ever a statement form (`name += expr`), never part of an
    /// expression. The parser rewrites it into `name = name + expr`, so it
    /// never reaches either backend.
    PlusEq,
    /// `=>` — separates a handler's class name from its body
    /// (`Greet => { ... }`). One of the two multi-character operators, the
    /// other being `+=`.
    Arrow,
    Minus,
    Star,
    Slash,
    /// `∈`
    In,
    /// `∉` — `x ∉ Name` is `not (x ∈ Name)`, and nothing more: the parser
    /// builds exactly that tree, so both backends inherit the answer from
    /// `∈` rather than having a second rule to keep in step.
    ///
    /// One character, like `≠` is one character to `=`'s one. Spelling it
    /// `not x ∈ Name` worked but read badly — `not` binds looser than `∈`,
    /// so the eye has to work out that the whole membership is what is being
    /// negated rather than `x`.
    NotIn,
    /// `∪` — a label that is one of two (`String ∪ Element`): the union of
    /// two sets of values, in the notation `∈` and `∉` already are.
    Union,
    /// `…` — an object label that allows fields it does not name:
    /// `{ _class ∈ String, … }`.
    Ellipsis,
    /// `≠`
    NotEq,
    Lt,
    Gt,
    /// `≤`
    Le,
    /// `≥`
    Ge,
    And,
    Or,
    Not,
    Assert,
    If,
    Loop,
    Over,
    Break,
    Continue,
    Link,
    /// `unlink <expr>` — closes a module opened by a `link` that ran
    /// inside a handler. A reserved word rather than a core particle so it
    /// reads as the exact mirror of `link`, and so `let unlink = ...` is a
    /// parse error instead of quietly shadowing it.
    Unlink,
    As,
    /// `send X { … } to y get r`: the receiver runs now, and this waits.
    Send,
    /// `emit X { … }`: an event, handled once the work at hand is done.
    Emit,
    To,
    /// The only valid `send` target today. A reserved word (not just a
    /// special-cased identifier) specifically so `let core = ...` is
    /// rejected at parse time rather than silently shadowing it.
    Core,
    /// `get` — binds a `send`'s result to a name. Always declares a fresh
    /// binding, shadowing like `let` — never a reassignment.
    Get,
    /// `is` — no operator of this language. Read so that a program written
    /// with it is told of `∈`.
    Is,
    /// `this` — the `send ... to this` target: a handler the program
    /// defines itself. A keyword rather than an ordinary name, so it can
    /// never also be a variable.
    This,
    /// `base` — the `emit ... to base` target: the handlers of every file
    /// that `link`s the one this statement sits in. Reserved for the
    /// same reason `this` is — it must never be a variable name.
    Base,
    /// `return` — a handler body's early exit with a result.
    Return,
    /// A block's body begins: the line after a block header is indented
    /// further than the header was. Zero-width and synthetic, like `Newline`
    /// — it stands at the first real character of the indented line.
    ///
    /// **Only outside brackets.** Inside `{`, `[` or `(` the lexer is
    /// counting a bracket, not a block, so indentation there is the author's
    /// own layout and produces nothing. That is what keeps a multi-line
    /// object literal free to indent however it reads best.
    Indent,
    /// A block's body ends: a line indented less than the one before it. One
    /// per level closed, and one per open level at end of input, so every
    /// `Indent` is matched.
    Dedent,
    /// Statement separator — a newline. Blank lines never produce one (see
    /// `tokenize`: consecutive separators are collapsed).
    ///
    /// A newline is the only spelling. `;` was a second one until 1.4.0,
    /// carried over from languages that need it and never used once in this
    /// repository's own corpus; once a `}` could end a statement there was
    /// nothing left that required it, and a redundant spelling is the thing
    /// this language keeps removing.
    Newline,
    Eof,
}

/// How a token is named in a message: as it is written in the program, or
/// in words for the ones that have no spelling (the end of a line, an
/// indented line). The derived `Debug` names (`LBrace`, `Ident("x")`) are
/// the compiler's own and meant nothing to the reader of an error.
impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let spelled = match self {
            Token::Ident(name) => return write!(f, "'{name}'"),
            Token::Number(n) => return write!(f, "the number {}", crate::value::Value::Number(*n)),
            Token::Str(text) => return write!(f, "the text {text:?}"),
            Token::InterpStr(_) => "a text",
            Token::True => "true",
            Token::False => "false",
            Token::Null => "null",
            Token::Equals => "=",
            Token::LBracket => "[",
            Token::RBracket => "]",
            Token::LBrace => "{",
            Token::RBrace => "}",
            Token::LParen => "(",
            Token::RParen => ")",
            Token::Colon => ":",
            Token::Comma => ",",
            Token::Dot => ".",
            Token::Plus => "+",
            Token::PlusEq => "+=",
            Token::Arrow => "=>",
            Token::Minus => "-",
            Token::Star => "*",
            Token::Slash => "/",
            Token::In => "∈",
            Token::NotIn => "∉",
            Token::Union => "∪",
            Token::Ellipsis => "…",
            Token::NotEq => "≠",
            Token::Lt => "<",
            Token::Gt => ">",
            Token::Le => "≤",
            Token::Ge => "≥",
            Token::And => "and",
            Token::Or => "or",
            Token::Not => "not",
            Token::Assert => "assert",
            Token::If => "if",
            Token::Loop => "loop",
            Token::Over => "over",
            Token::Break => "break",
            Token::Continue => "continue",
            Token::Link => "link",
            Token::Unlink => "unlink",
            Token::As => "as",
            Token::Send => "send",
            Token::Emit => "emit",
            Token::To => "to",
            Token::Core => "core",
            Token::Get => "get",
            Token::Is => "is",
            Token::This => "this",
            Token::Base => "base",
            Token::Return => "return",
            Token::Indent => return f.write_str("an indented line"),
            Token::Dedent => return f.write_str("a line indented less"),
            Token::Newline => return f.write_str("the end of the line"),
            Token::Eof => return f.write_str("the end of the file"),
        };
        write!(f, "'{spelled}'")
    }
}

/// Tokens plus where each one started — the two are always produced
/// together, so they travel together rather than as two arguments every
/// caller has to keep in step.
pub struct Lexed {
    pub tokens: Vec<Token>,
    /// Char offset into the source where `tokens[i]` starts, same length as
    /// `tokens`. Char, not byte, so a multi-byte operator earlier on the line
    /// doesn't skew the column — see `span::render`.
    pub starts: Vec<u32>,
    /// Char offset just past `tokens[i]` — `starts[i]..ends[i]` slices the
    /// token's exact source text. Same length as `tokens` and `starts`. The
    /// two synthetic end-of-input tokens (a trailing `Newline`, then `Eof`)
    /// are zero-width: their `ends` equals their `starts`, since neither
    /// covers real source text. Consumers that want a token's literal
    /// spelling (`crates/code-lsp`'s semantic tokens; the
    /// formatter) slice `src` with this instead
    /// of re-deriving it from the `Token` payload, which is lossy (a
    /// `Number` is an `f64`, not the digits as written; `+=` is rewritten
    /// away by the parser, never even reaching this struct's consumers).
    pub ends: Vec<u32>,
}

const BYTE_ORDER_MARK: char = '\u{feff}';

/// The first character that may stand nowhere in a file, a comment and a text
/// included, and why: a zero, and those that change the direction a line is
/// shown in, with which it can be made to look like another program.
fn hidden(chars: &[char]) -> Option<(usize, String)> {
    let found = |c: &char| matches!(c, '\0' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let at = chars.iter().position(found)?;
    let number = chars[at] as u32;
    let why = match number {
        0 => "a file cannot hold U+0000 — a text ends at its first zero".to_string(),
        _ => format!(
            "a file cannot hold U+{number:04X}: it cannot be seen, and it changes the order the \
             line is shown in — in a text it is written '\\u{{{number:x}}}'"
        ),
    };
    Some((at, why))
}

/// Whether a reader would not see `c` and has to be told which one it is.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c as u32, 0xAD | 0x180E | 0x200B..=0x200F | 0x2060..=0x206F
            | 0xFE00..=0xFE0F | 0xFEFF | 0xE0000..=0xE007F)
}

/// Whether everything before `at` on its line is whitespace — i.e. `at` is
/// the first thing written on that line.
fn line_so_far_is_blank(chars: &[char], at: usize) -> bool {
    chars[..at]
        .iter()
        .rev()
        .take_while(|&&c| c != '\n')
        .all(|c| c.is_whitespace())
}

pub fn tokenize(src: &str) -> Result<Lexed, Located> {
    let chars: Vec<char> = src.chars().collect();
    if let Some((at, why)) = hidden(&chars) {
        return Err(Located::at(at, why));
    }
    // The mark some Windows editors start a file with says how it is encoded,
    // and is nothing of the program.
    let mut i = usize::from(chars.first() == Some(&BYTE_ORDER_MARK));
    let mut tokens = Vec::new();
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut last_was_separator = true; // suppress a leading Newline
                                       // The brackets we are inside, outermost first. Indentation is only
                                       // structure outside all of them; inside one the closer is what ends the
                                       // construct, so a multi-line literal lays itself out however its author
                                       // likes.
    let mut open: Vec<char> = Vec::new();
    // Columns of the block levels currently open, outermost first. The 0 is
    // the file's own top level and is never popped.
    let mut indents: Vec<usize> = vec![0];

    while i < chars.len() {
        let c = chars[i];
        // Whitespace and comments `continue` before reaching any push below,
        // so this is always the first char of whatever token is pushed next.
        let start = i;

        if c == '\n' {
            // Round brackets hold one value, so a line's end in them parts
            // nothing: a long one goes on below. In the others it parts two
            // items.
            if !last_was_separator && open.last() != Some(&'(') {
                tokens.push(Token::Newline);
                starts.push(start as u32);
                ends.push(start as u32 + 1);
                last_was_separator = true;
            }
            i += 1;
            continue;
        }

        if c.is_whitespace() {
            i += 1;
            continue;
        }

        // A line that *opens* with `--` is a comment from before 1.4.0.
        //
        // Caught here rather than in the parser because the parser never sees
        // it: a comment's prose is not a token stream, and this repository's
        // own comments are full of backticks, so the lexer would fail on the
        // text long before anything could recognise the `--`. Answering at
        // the marker means the message survives whatever follows it.
        //
        // Only at the start of a line, and that is the whole safety argument.
        // `--` is no longer special anywhere else: `5--1` is `5 - -1`, which
        // is exactly the ambiguity removing the old marker resolved, so
        // refusing `--` outright the way `!` and `;` are refused would take
        // real arithmetic with it. What this gives up is a `--2` written
        // alone on a continuation line inside a multi-line literal, where
        // double negation and an old comment look identical; `- -2` says it
        // without the guess.
        if c == '-' && chars.get(i + 1) == Some(&'-') && line_so_far_is_blank(&chars, i) {
            return Err(Located::at(
                i,
                "`--` is not a comment — the marker is `|`. (It changed in 1.4.0; \
                 `--` now reads as two minus signs.)",
            ));
        }

        // `|` line comment. One character, because unlike the `--` it
        // replaced there is nothing to tell it apart from: `|` is not an
        // operator here and never was, so the second character `--` needed
        // to escape `-`'s own meaning would buy nothing.
        if c == '|' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        // The first real character of a line, outside any bracket: this is
        // where a block opens or closes. Comment-only and blank lines never
        // reach here — both `continue` above — so neither disturbs the
        // structure, which is what lets a comment sit at any indentation.
        if open.is_empty() && line_so_far_is_blank(&chars, i) {
            let line_start = chars[..i]
                .iter()
                .rposition(|&c| c == '\n')
                .map(|n| n + 1)
                .unwrap_or(0);
            // A tab is not a width, it is a request that every reader's
            // editor agree about one — and they do not. Refused at the
            // marker rather than silently counted as one column.
            if let Some(offset) = chars[line_start..i].iter().position(|&c| c == '\t') {
                return Err(Located::at(
                    line_start + offset,
                    "a tab in a line's indentation — indent with spaces, since \
                     a block's depth is now what a line means",
                ));
            }
            let indent = i - line_start;
            let current = *indents.last().expect("the top level is never popped");
            if indent > current {
                indents.push(indent);
                tokens.push(Token::Indent);
                starts.push(i as u32);
                ends.push(i as u32);
            } else {
                while indent < *indents.last().expect("the top level is never popped") {
                    indents.pop();
                    tokens.push(Token::Dedent);
                    starts.push(i as u32);
                    ends.push(i as u32);
                }
                // Closing levels landed somewhere between two of them: the
                // line belongs to no block that is open, which is a layout
                // the reader cannot resolve either.
                if indent != *indents.last().expect("the top level is never popped") {
                    return Err(Located::at(
                        i,
                        "this line's indentation matches no block that is open",
                    ));
                }
            }
        }

        // `!` used to begin `!=`. Now that inequality is `≠` it has no
        // meaning at all, and a bare `!` is overwhelmingly likely to be
        // someone reaching for the operator that moved.
        if c == '!' {
            return Err(Located::at(
                i,
                match chars.get(i + 1) {
                    Some('=') => format!(
                        "unexpected character '!' (inequality is '≠') — {}",
                        crate::symbols::how("!=", '≠')
                    ),
                    _ => "unexpected character '!' — a boolean is turned round by 'not'".into(),
                },
            ));
        }

        // `;` was a second spelling of the statement separator until 1.4.0.
        // Anyone typing one is reaching for a separator, so say which one
        // there is rather than reporting an unknown character.
        if c == ';' {
            return Err(Located::at(
                i,
                "unexpected character ';' — a newline separates statements, \
                 and a '}' ends the last one in a block",
            ));
        }

        // The two-character operators, checked before the single-character
        // table below so their first character isn't consumed on its own.
        // There are exactly two — the comparison operators are each one
        // character, which is what `==`/`<=`/`>=` are rejected for.
        if c == '+' && chars.get(i + 1) == Some(&'=') {
            tokens.push(Token::PlusEq);
            starts.push(start as u32);
            ends.push(start as u32 + 2);
            last_was_separator = false;
            i += 2;
            continue;
        }

        // `=>` introduces a handler body. Checked before `=` so the arrow
        // never decays into an equality followed by a stray `>`.
        if c == '=' && chars.get(i + 1) == Some(&'>') {
            tokens.push(Token::Arrow);
            starts.push(start as u32);
            ends.push(start as u32 + 2);
            last_was_separator = false;
            i += 2;
            continue;
        }

        if let Some(tok) = match c {
            '[' => Some(Token::LBracket),
            ']' => Some(Token::RBracket),
            '{' => Some(Token::LBrace),
            '}' => Some(Token::RBrace),
            '(' => Some(Token::LParen),
            ')' => Some(Token::RParen),
            ':' => Some(Token::Colon),
            ',' => Some(Token::Comma),
            '.' => Some(Token::Dot),
            '+' => Some(Token::Plus),
            '-' => Some(Token::Minus),
            '*' => Some(Token::Star),
            '/' => Some(Token::Slash),
            // Every comparison operator is exactly one character — there
            // are no multi-character operators in the language at all.
            '=' => Some(Token::Equals),
            '<' => Some(Token::Lt),
            '>' => Some(Token::Gt),
            '≠' => Some(Token::NotEq),
            // The membership operator: `x ∈ String` asks, and
            // `let a ∈ String = …` says. One character, like every other
            // operator in the language.
            '∈' => Some(Token::In),
            '∉' => Some(Token::NotIn),
            '∪' => Some(Token::Union),
            '…' => Some(Token::Ellipsis),
            '≤' => Some(Token::Le),
            '≥' => Some(Token::Ge),
            _ => None,
        } {
            match tok {
                Token::LBrace | Token::LBracket | Token::LParen => open.push(c),
                // An unmatched closer is the parser's
                // error to report, with the context to say what was expected.
                // Any closer closes: a range ends as it likes, `xs[0, 3)`.
                Token::RBrace | Token::RBracket | Token::RParen => {
                    open.pop();
                }
                _ => {}
            }
            tokens.push(tok);
            starts.push(start as u32);
            ends.push(start as u32 + 1);
            last_was_separator = false;
            i += 1;
            continue;
        }

        if c == '"' {
            i += 1;
            let mut s = String::new();
            let mut parts: Vec<StringPart> = Vec::new();
            loop {
                match chars.get(i) {
                    // Points at the opening quote, not the end of the file:
                    // the quote is what the reader has to go find.
                    None => return Err(Located::at(start, "unterminated string literal")),
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        i += 1;
                        match chars.get(i) {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some('r') => s.push('\r'),
                            Some('"') => s.push('"'),
                            Some('\\') => s.push('\\'),
                            // The one escape that exists only because `$` is
                            // otherwise mandatory-interpolation: without it a
                            // literal dollar would be unwritable, not merely
                            // awkward (`"costs $5"` would be a lex error).
                            Some('$') => s.push('$'),
                            Some('u') => {
                                let (character, last) = code_point(&chars, i)
                                    .map_err(|message| Located::at(i - 1, message))?;
                                s.push(character);
                                i = last;
                            }
                            Some(other) => {
                                return Err(Located::at(
                                    i - 1,
                                    format!(
                                        "unknown escape '\\{other}' — a string has \\n, \\t, \\r, \
                                         \\\", \\\\, \\$ and \\u{{…}}"
                                    ),
                                ))
                            }
                            None => return Err(Located::at(start, "unterminated string literal")),
                        }
                        i += 1;
                    }
                    Some('$') => {
                        let dollar = i;
                        i += 1;
                        let name_start = i;
                        if !matches!(chars.get(i), Some(c) if c.is_alphabetic() || *c == '_') {
                            return Err(Located::at(
                                dollar,
                                "'$' in a string must start an interpolation ($name); \
                                 write '\\$' for a literal dollar sign",
                            ));
                        }
                        while matches!(chars.get(i), Some(c) if c.is_alphanumeric() || *c == '_') {
                            i += 1;
                        }
                        let name: String = chars[name_start..i].iter().collect();

                        // `.field`, as many as are written. A dot followed by
                        // anything else is literal text — `"$total."` ends a
                        // sentence, and a reader who meant a field would have
                        // written one. So does a `[` that begins neither a
                        // name nor a number.
                        let mut steps = Vec::new();
                        loop {
                            let next = chars.get(i + 1);
                            let named = next.is_some_and(|c| c.is_alphabetic() || *c == '_');
                            let numbered = next.is_some_and(|c| c.is_ascii_digit() || *c == '-');
                            match chars.get(i) {
                                Some('.') if named => {
                                    let end = word_end(&chars, i + 1);
                                    steps.push(Step::Field(chars[i + 1..end].iter().collect()));
                                    i = end;
                                }
                                Some('[') if named || numbered => {
                                    let (step, end) = index_in_text(&chars, i + 1)
                                        .map_err(|message| Located::at(i, message))?;
                                    steps.push(step);
                                    i = end;
                                }
                                _ => break,
                            }
                        }

                        if !s.is_empty() {
                            parts.push(StringPart::Lit(std::mem::take(&mut s)));
                        }
                        parts.push(StringPart::Var { name, steps });
                    }
                    // A line of a text ends the same way on every system: one
                    // saved on Windows is the text it is elsewhere.
                    Some('\r') if chars.get(i + 1) == Some(&'\n') => i += 1,
                    Some(ch) => {
                        s.push(*ch);
                        i += 1;
                    }
                }
            }
            let tok = if parts.is_empty() {
                Token::Str(s)
            } else {
                if !s.is_empty() {
                    parts.push(StringPart::Lit(s));
                }
                Token::InterpStr(parts)
            };
            tokens.push(tok);
            starts.push(start as u32);
            ends.push(i as u32);
            last_was_separator = false;
            continue;
        }

        if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            // `1e3`, `0x10`, `1_000`: a letter or `_` straight after the
            // digits can only be another language's way of writing a number.
            if i < chars.len() && (chars[i].is_alphabetic() || chars[i] == '_') {
                let mut end = i;
                while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let written: String = chars[start..end].iter().collect();
                return Err(Located::at(
                    start,
                    format!(
                        "'{written}' is not a number here — a number is plain decimal digits, \
                         with no exponent, hex or '_' (1e3 is written 1000)"
                    ),
                ));
            }
            let text: String = chars[start..i].iter().collect();
            if let Some(whole) = text.strip_suffix('.').filter(|n| !n.contains('.')) {
                return Err(Located::at(
                    start,
                    format!("'{text}' is not a number here — write {whole}, or {whole}.0"),
                ));
            }
            let n: f64 = text
                .parse()
                .map_err(|_| Located::at(start, format!("invalid number literal '{text}'")))?;
            if !n.is_finite() {
                return Err(Located::at(
                    start,
                    format!(
                        "a number of {} digits is larger than a Number can hold",
                        text.len()
                    ),
                ));
            }
            if !text.contains('.') && !held(&text, n) {
                return Err(Located::at(
                    start,
                    format!(
                        "a Number cannot hold {text} — the nearest it can is {n:.0}; an identifier \
                         is better written as a String, \"{text}\""
                    ),
                ));
            }
            tokens.push(Token::Number(n));
            starts.push(start as u32);
            ends.push(i as u32);
            last_was_separator = false;
            continue;
        }

        if c.is_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            // Where only a name can stand, every word is one: `mail.to`,
            // `{ to = "ada" }`.
            let field = matches!(tokens.last(), Some(Token::Dot))
                || (open.last() == Some(&'{') && at_field(&tokens));
            let tok = match word(&text) {
                Some(word) if !field => word,
                _ => Token::Ident(text),
            };
            tokens.push(tok);
            starts.push(start as u32);
            ends.push(i as u32);
            last_was_separator = false;
            continue;
        }

        let word: String = chars[i..]
            .iter()
            .enumerate()
            .take_while(|(at, c)| *at == 0 || c.is_alphabetic())
            .map(|(_, c)| c)
            .collect();
        let known = crate::symbols::SYMBOLS
            .iter()
            .find(|(typed, _)| *typed == word);
        return Err(Located::at(
            i,
            match known {
                Some((typed, symbol)) => {
                    let how = crate::symbols::how(typed, *symbol);
                    format!("unexpected character '{c}' — {how}")
                }
                None if matches!(c, '\u{300}'..='\u{36f}') => format!(
                    "unexpected character U+{:04X}, an accent on the letter before it — write \
                     the two as one character",
                    c as u32
                ),
                None if unseen(c) => format!(
                    "unexpected character U+{:04X}, which cannot be seen — take it out",
                    c as u32
                ),
                None => format!("unexpected character '{c}'"),
            },
        ));
    }

    // Both synthetic: they stand at the end of the source, which is exactly
    // where an "unexpected end of input" error wants to point. Zero-width —
    // see `Lexed::ends`.
    if !last_was_separator {
        tokens.push(Token::Newline);
        starts.push(chars.len() as u32);
        ends.push(chars.len() as u32);
    }
    // End of input closes every block still open, so the parser never has to
    // treat the last one differently from the rest.
    while indents.len() > 1 {
        indents.pop();
        tokens.push(Token::Dedent);
        starts.push(chars.len() as u32);
        ends.push(chars.len() as u32);
    }
    tokens.push(Token::Eof);
    starts.push(chars.len() as u32);
    ends.push(chars.len() as u32);
    Ok(Lexed {
        tokens,
        starts,
        ends,
    })
}

/// The language's own words. A new one is read only where no name could stand
/// (as `pass`, `type` and `of` are, by the parser), so that a program that calls
/// something by it goes on running: `docs/reference/versions.md`.
fn word(text: &str) -> Option<Token> {
    Some(match text {
        "true" => Token::True,
        "false" => Token::False,
        "null" => Token::Null,
        "and" => Token::And,
        "or" => Token::Or,
        "not" => Token::Not,
        "assert" => Token::Assert,
        "if" => Token::If,
        "loop" => Token::Loop,
        "over" => Token::Over,
        "break" => Token::Break,
        "continue" => Token::Continue,
        "link" => Token::Link,
        "unlink" => Token::Unlink,
        "as" => Token::As,
        "send" => Token::Send,
        "emit" => Token::Emit,
        "to" => Token::To,
        "core" => Token::Core,
        "get" => Token::Get,
        "is" => Token::Is,
        "this" => Token::This,
        "base" => Token::Base,
        "return" => Token::Return,
        _ => return None,
    })
}

/// Whether nothing can be called `name`, a field aside.
pub fn is_word(name: &str) -> bool {
    word(name).is_some()
}

/// Whether what comes next between `{` and `}` is a field's name: braces hold
/// fields alone, and each starts after the `{`, a comma or a line's end that
/// is not in the middle of one (`a =`, `A ∪`).
fn at_field(tokens: &[Token]) -> bool {
    match tokens {
        [.., Token::LBrace | Token::Comma] => true,
        [.., before, Token::Newline] => !matches!(before, Token::Equals | Token::Union),
        _ => false,
    }
}

/// Where the name that starts at `at` ends.
fn word_end(chars: &[char], at: usize) -> usize {
    let rest = chars[at..].iter();
    at + rest
        .take_while(|c| c.is_alphanumeric() || **c == '_')
        .count()
}

/// What stands between the `[` and the `]` after a name in a text, and where
/// the text goes on; `at` is behind the `[`.
fn index_in_text(chars: &[char], at: usize) -> Result<(Step, usize), String> {
    let end = word_end(chars, at);
    let index: String = chars[at..end].iter().collect();
    let step = match index.chars().next() {
        Some(first) if first.is_ascii_digit() => index.parse().ok().map(Step::At),
        Some(_) => Some(Step::AtName(index)),
        None => None,
    };
    match step {
        Some(step) if chars.get(end) == Some(&']') => Ok((step, end + 1)),
        _ => Err(
            "a text reads one element by a number or a name, `$xs[0]` or `$xs[i]` — give \
             anything else a name on a line above. A '[' that is only text is written '\\u{5b}'"
                .to_string(),
        ),
    }
}

/// Whether `n`, the nearest Number to the whole number `digits` spell, is that
/// number. Must match `runtime.c`'s `code_number_kept`.
fn held(digits: &str, n: f64) -> bool {
    let digits = digits.trim_start_matches('0');
    // Below 2^53 every one is held.
    digits.len() < 16 || format!("{n:.0}") == digits
}

/// The character a `\u{…}` stands for, and where its `}` is; `at` is its `u`.
fn code_point(chars: &[char], at: usize) -> Result<(char, usize), String> {
    let shape = "write a character by its code point as '\\u{…}', one to six hex digits, like \
                 '\\u{e9}' for é";
    let digits: String = match chars.get(at + 1) {
        Some('{') => {
            let digits = chars[at + 2..].iter();
            digits.take_while(|c| c.is_ascii_hexdigit()).collect()
        }
        _ => return Err(shape.to_string()),
    };
    let last = at + 2 + digits.len();
    if chars.get(last) != Some(&'}') || !(1..=6).contains(&digits.len()) {
        return Err(shape.to_string());
    }
    let number = u32::from_str_radix(&digits, 16).map_err(|e| e.to_string())?;
    match char::from_u32(number) {
        Some('\0') => Err("a string cannot hold '\\u{0}' — a text ends at its first zero".into()),
        Some(character) => Ok((character, last)),
        None if number > 0x10FFFF => Err(format!(
            "'\\u{{{digits}}}' is no character — the last one is '\\u{{10FFFF}}'"
        )),
        None => Err(format!(
            "'\\u{{{digits}}}' is no character but half of a pair, as JSON and JavaScript write \
             one past FFFF — write the whole character's own code point"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Indentation is structure outside brackets and layout inside them —
    /// the one rule the whole design rests on.
    #[test]
    fn indentation_is_structure_outside_brackets_and_layout_inside() {
        let kinds = |src: &str| {
            tokenize(src)
                .unwrap()
                .tokens
                .into_iter()
                .filter(|t| matches!(t, Token::Indent | Token::Dedent))
                .collect::<Vec<_>>()
        };

        // One block, opened by the indent and closed at end of input.
        assert_eq!(
            kinds("if a\n    assert b\n"),
            vec![Token::Indent, Token::Dedent]
        );

        // Two levels, both closed by the single outdent back to column 0.
        assert_eq!(
            kinds("if a\n    if b\n        assert c\nassert d\n"),
            vec![Token::Indent, Token::Indent, Token::Dedent, Token::Dedent]
        );

        // Inside a literal the same shape produces nothing at all.
        assert_eq!(kinds("o = {\n    a = 1,\n    b = 2\n}\n"), vec![]);

        // Blank and comment-only lines do not disturb the structure, which
        // is what lets a comment sit wherever it reads best.
        assert_eq!(
            kinds("if a\n\n  | note\n    assert b\n"),
            vec![Token::Indent, Token::Dedent]
        );
    }

    /// A line that closes past one open level but lands on none of them is
    /// refused rather than guessed at.
    #[test]
    fn a_code_point_that_is_no_character_is_refused_with_the_reason() {
        for (text, reason) in [
            ("\\u{D800}", "half of a pair"),
            ("\\u{110000}", "the last one is"),
            ("\\u{0}", "ends at its first zero"),
            ("\\u{}", "one to six hex digits"),
            ("\\u{1234567}", "one to six hex digits"),
            ("\\u{41", "one to six hex digits"),
            ("\\u0041", "one to six hex digits"),
            ("\\x41", "unknown escape"),
        ] {
            let Err(err) = tokenize(&format!("a = \"é{text}\"")) else {
                panic!("{text} must be refused");
            };
            assert!(err.msg.contains(reason), "{text}: {}", err.msg);
            assert_eq!(err.at, Some(6), "{text}");
        }
    }

    #[test]
    fn a_written_string_reads_back() {
        let text = "a\r\n\t\"\\$ é \u{1}\u{7f}😀";
        let source = crate::ast::written(text);
        assert!(
            source.contains("\\r") && source.contains("\\u{1}"),
            "{source}"
        );
        assert_eq!(
            tokenize(&source).unwrap().tokens[0],
            Token::Str(text.into())
        );
    }

    #[test]
    fn an_indentation_matching_no_open_block_is_refused() {
        let Err(err) = tokenize("if a\n        assert b\n    assert c\n") else {
            panic!("that layout matches no open block, so it must not lex");
        };
        assert!(
            err.msg.contains("matches no block that is open"),
            "{}",
            err.msg
        );
    }

    /// `starts[i]..ends[i]` must slice back exactly the substring that
    /// produced `tokens[i]` — the property every `Lexed::ends` consumer
    /// relies on (see its doc comment).
    #[test]
    fn ends_slice_back_the_source_text() {
        let src = "n += 1.50 | a comment\nsend Foo {} to core get t\n\"a\\nb\"";
        let lexed = tokenize(src).unwrap();
        let chars: Vec<char> = src.chars().collect();
        let mut texts = Vec::new();
        for (start, end) in lexed.starts.iter().zip(&lexed.ends) {
            let text: String = chars[*start as usize..*end as usize].iter().collect();
            texts.push(text);
        }
        assert_eq!(
            texts,
            vec![
                "n",
                "+=",
                "1.50",
                "\n",
                "send",
                "Foo",
                "{",
                "}",
                "to",
                "core",
                "get",
                "t",
                "\n",
                "\"a\\nb\"",
                "",
                "",
            ],
        );
    }
}
