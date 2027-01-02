// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code repl`: a `Session` at a terminal, or over whatever stdin is.

use std::io::{BufRead, IsTerminal};
use std::sync::{mpsc, Arc};

use crate::interpreter::Wakeup;
use crate::lexer::{tokenize, Lexed, Token};
use crate::session::{spelled, Session};

/// What an entry still waits for.
#[derive(PartialEq, Clone, Copy, Debug)]
enum Open {
    /// Nothing: it is whole, or wrong already.
    Nothing,
    /// A bracket is not closed.
    Bracket,
    /// The lines of a body, which are indented and which an empty line ends.
    Body,
}

fn open(entry: &str) -> Open {
    if entry.ends_with("\n\n") {
        return Open::Nothing;
    }
    let Ok(Lexed { tokens, .. }) = tokenize(entry) else {
        return Open::Nothing;
    };
    let mut depth = 0usize;
    // Of the first statement's line: whether its body stands on it already.
    let mut header = true;
    let mut comma = false;
    let mut last = None;
    for token in &tokens {
        match token {
            Token::LBrace | Token::LBracket | Token::LParen => depth += 1,
            Token::RBrace | Token::RBracket | Token::RParen => depth = depth.saturating_sub(1),
            // A field's line ends too, within its brackets.
            Token::Newline | Token::Indent | Token::Eof if depth == 0 => header = false,
            // `loop i, x over xs`: these commas part names.
            Token::Over if header => comma = false,
            Token::Comma if header && depth == 0 => comma = true,
            _ => {}
        }
        if header {
            last = Some(token);
        }
    }
    let waits = match tokens.first() {
        Some(Token::If | Token::Loop) => !comma,
        _ => last == Some(&Token::Arrow),
    };
    match (depth > 0, waits) {
        (true, _) => Open::Bracket,
        (false, true) => Open::Body,
        (false, false) => Open::Nothing,
    }
}

enum Line {
    Typed(String),
    /// Ctrl-C: the entry is given up.
    Dropped,
    End,
}

/// What is asked of whoever reads the lines.
struct Ask {
    more: bool,
    /// What the line starts with already.
    indent: &'static str,
}

/// Reads on a thread of its own, so that what a module sends is handled while
/// nothing is typed.
fn reader(asked: mpsc::Receiver<Ask>, lines: mpsc::Sender<Line>, wakeup: Arc<Wakeup>) {
    let mut editor = match std::io::stdin().is_terminal() {
        true => rustyline::DefaultEditor::new().ok(),
        false => None,
    };
    for ask in asked {
        let line = match &mut editor {
            Some(editor) => {
                let prompt = if ask.more { "... " } else { "> " };
                match editor.readline_with_initial(prompt, (ask.indent, "")) {
                    Ok(line) => {
                        let _ = editor.add_history_entry(line.as_str());
                        Line::Typed(line)
                    }
                    Err(rustyline::error::ReadlineError::Interrupted) => Line::Dropped,
                    Err(_) => Line::End,
                }
            }
            None => {
                let mut line = String::new();
                match std::io::stdin().lock().read_line(&mut line) {
                    Ok(0) | Err(_) => Line::End,
                    Ok(_) => Line::Typed(line.trim_end_matches(['\n', '\r']).to_string()),
                }
            }
        };
        let end = matches!(line, Line::End);
        let sent = lines.send(line);
        wakeup.signal();
        if end || sent.is_err() {
            return;
        }
    }
}

/// The session at a terminal, or over whatever stdin is, to its end.
pub fn run() {
    let typed_at = std::io::stdin().is_terminal();
    if typed_at {
        println!(
            "Code {}. Type a line to run it; ctrl-D leaves.",
            env!("CARGO_PKG_VERSION")
        );
    }
    let dir = std::env::current_dir().unwrap_or_default();
    let mut session = Session::new(&dir);
    let (ask, asked) = mpsc::channel();
    let (line, lines) = mpsc::channel();
    let wakeup = session.wakeup();
    let theirs = Arc::clone(&wakeup);
    std::thread::spawn(move || reader(asked, line, theirs));

    let mut entry = String::new();
    let mut waits = Open::Nothing;
    loop {
        let more = !entry.is_empty();
        let indent = if waits == Open::Body { "    " } else { "" };
        if ask.send(Ask { more, indent }).is_err() {
            break;
        }
        let line = loop {
            if let Err(message) = session.hear() {
                eprintln!("error: {message}");
            }
            match lines.try_recv() {
                Ok(line) => break line,
                Err(mpsc::TryRecvError::Empty) => wakeup.rest(),
                Err(mpsc::TryRecvError::Disconnected) => break Line::End,
            }
        };
        let line = match line {
            Line::Typed(line) => line,
            Line::Dropped => {
                entry.clear();
                waits = Open::Nothing;
                continue;
            }
            Line::End => {
                enter(&mut session, &entry);
                break;
            }
        };
        let line = line.trim_end();
        // A file read this way has empty lines within a body.
        if more && line.is_empty() && !typed_at {
            continue;
        }
        if waits == Open::Body && !line.is_empty() && !line.starts_with(' ') {
            enter(&mut session, &std::mem::take(&mut entry));
        }
        if entry.is_empty() && matches!(line, "exit" | "quit") {
            break;
        }
        entry.push_str(line);
        entry.push('\n');
        waits = open(&entry);
        if waits == Open::Nothing {
            enter(&mut session, &std::mem::take(&mut entry));
        }
    }
}

fn enter(session: &mut Session, entry: &str) {
    if entry.trim().is_empty() {
        return;
    }
    match session.enter(entry) {
        Ok(Some(value)) => println!("{}", spelled(&value)),
        Ok(None) => {}
        Err(message) => eprintln!("error: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_ends_where_it_is_whole() {
        let nothing = [
            "x = 1\n",
            "Go => return 1\n",
            "if a, b = 1\n",
            "loop i, x over xs, y += x\n",
            "x = }\n",
            "Go =>\n    return 1\n\n",
            "x = [\n\n",
            "@\n",
            "x = \"a\n",
        ];
        let body = [
            "Go { a ∈ Number } =>\n",
            "Go {\n    a ∈ Number\n} =>\n",
            "Go =>\n    x = [1]\n",
            "if a\n",
            "loop i, x over xs\n",
            "loop\n",
        ];
        let bracket = [
            "x = [\n",
            "x = {\n    a = 1\n",
            "Go {\n",
            "Go =>\n    x = [\n",
        ];
        for (entries, wanted) in [
            (&nothing[..], Open::Nothing),
            (&body, Open::Body),
            (&bracket, Open::Bracket),
        ] {
            for entry in entries {
                assert_eq!(open(entry), wanted, "{entry:?}");
            }
        }
    }
}
