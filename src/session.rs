// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A program that grows an entry at a time, as `code repl` has it typed, and
//! as a debugger works out a value it is asked for.
//!
//! Each entry is added to the program so far and only what is new runs, in
//! one environment that lives as long as the session. So the rules are a
//! file's — a name keeps the type it first held, an undefined one is refused
//! before anything runs — and handlers, `type`s and links work as they do
//! there. A handler or a `type` given again takes the place of the first.
//!
//! It interprets, always. Both backends are held to the same behaviour, and
//! compiling a line to run it once is slower than running it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::ast::{EmitResult, NativeFormat, Program, Stmt};
use crate::interpreter::{self, Environment, Wakeup};
use crate::lexer::{tokenize, Lexed, Token};
use crate::loader::{FilesystemResolver, ModuleResolver, ResolvedModule};
use crate::value::Value;

/// Where the value of an entry that is only a value is held until it is
/// shown. No program can write this name: it is not a word.
const SHOWN: &str = "shown now";

pub struct Session {
    /// Boxed, as `interpreter::run_with` does: a module that asks this
    /// program something keeps its address.
    env: Box<Environment>,
    /// The program so far, statement by statement.
    kept: Vec<Kept>,
    files: Files,
    /// Whether types are looked at before an entry runs.
    checks: bool,
}

struct Kept {
    text: String,
    defines: Option<Defines>,
}

#[derive(PartialEq, Clone)]
enum Defines {
    Handler(String),
    Type(String),
}

/// Finds what an entry links, and keeps each file as it was when it was
/// linked: its top level ran then, and runs no more.
struct Files {
    entry: String,
    text: RefCell<String>,
    linked: RefCell<HashMap<(String, String), (String, String)>>,
}

impl ModuleResolver for Files {
    fn resolve_entry(&self, _: &str) -> Result<ResolvedModule, String> {
        Ok(ResolvedModule::Source {
            identity: self.entry.clone(),
            text: self.text.borrow().clone(),
        })
    }

    fn resolve(&self, from: &str, reference: &str) -> Result<ResolvedModule, String> {
        let asked = (from.to_string(), reference.to_string());
        if let Some((identity, text)) = self.linked.borrow().get(&asked).cloned() {
            return Ok(ResolvedModule::Source { identity, text });
        }
        let found = FilesystemResolver.resolve(from, reference)?;
        match &found {
            ResolvedModule::Source { identity, text } => {
                let file = (identity.clone(), text.clone());
                self.linked.borrow_mut().insert(asked, file);
            }
            ResolvedModule::Native {
                format: NativeFormat::Static { .. },
                path,
                ..
            } => {
                return Err(format!(
                    "'{path}' is linked when a program is built; link the module's .so here"
                ));
            }
            ResolvedModule::Native { .. } => {}
        }
        Ok(found)
    }
}

impl Session {
    /// One that links as a file in `dir` would.
    pub fn new(dir: &Path) -> Session {
        Session {
            env: Box::new(Environment::default()),
            kept: Vec::new(),
            files: Files {
                entry: dir.join("session").to_string_lossy().into_owned(),
                text: RefCell::new(String::new()),
                linked: RefCell::new(HashMap::new()),
            },
            checks: true,
        }
    }

    /// One that runs what its types would refuse, as `--no-check` does: for
    /// asking about values that are there already, whatever they may be.
    pub fn unchecked(dir: &Path) -> Session {
        let mut session = Session::new(dir);
        session.checks = false;
        session
    }

    /// Refuses what `code run` refuses. The first error: what was typed is
    /// typed again, and the next is said then.
    fn checked(&self, program: &Program) -> Result<(), String> {
        let refuse = match self.checks {
            true => crate::diagnostics::refuse_errors,
            false => crate::diagnostics::refuse_unrunnable,
        };
        refuse(program).map_err(|errors| {
            let first = errors.split("\n\nerror: ").next();
            first.unwrap_or_default().to_string()
        })
    }

    /// Runs one entry. What it is worth is answered when it is a value, or an
    /// `send` that nothing `get`s; anything else answers nothing.
    pub fn enter(&mut self, entry: &str) -> Result<Option<Value>, String> {
        let written = crate::symbols::written(entry).map(|(text, _)| text);
        let entry = written.as_deref().unwrap_or(entry);
        let Entry {
            text,
            statements: new,
            is_value,
        } = split(entry)?;
        if new.is_empty() {
            return Ok(None);
        }
        let given: Vec<_> = new.iter().filter_map(|kept| kept.defines.clone()).collect();
        let keep = |kept: &&Kept| !kept.defines.as_ref().is_some_and(|d| given.contains(d));
        let old: Vec<&Kept> = self.kept.iter().filter(keep).collect();
        let done = old.len();
        // The entry as it was typed, so that a place in it is a place there.
        let mut before: String = old.iter().map(|kept| format!("{}\n", kept.text)).collect();
        let lines = before.lines().count() + usize::from(is_value);
        before.push_str(&text);
        let file = crate::loader::display_path(&self.files.entry).to_string();
        let here = |message| in_entry(message, &file, entry, lines);
        let mut program = self.load(before).map_err(here)?;

        let mut shows = false;
        if let Some(last) = program.statements.last_mut() {
            match last {
                Stmt::Assign { name, .. } if is_value => {
                    *name = SHOWN.to_string();
                    shows = true;
                }
                Stmt::Send { result, .. } if result.is_none() => {
                    *result = Some(EmitResult::Whole(SHOWN.to_string()));
                    shows = true;
                }
                _ => {}
            }
        }
        self.checked(&program).map_err(here)?;
        let outcome = interpreter::go_on(&program, done, &self.env);
        self.kept.retain(|kept| keep(&kept));
        match outcome {
            Ok(()) => {
                let last = new.len() - usize::from(is_value);
                self.kept.extend(new.into_iter().take(last));
                Ok(if shows { self.env.get(SHOWN) } else { None })
            }
            Err((ran, message)) => {
                self.keep_what_ran(new, ran - done);
                Err(here(message))
            }
        }
    }

    /// After an entry that failed: what ran has run, and what it defines is
    /// defined, as far as that still makes a program.
    fn keep_what_ran(&mut self, new: Vec<Kept>, ran: usize) {
        let before = self.kept.len();
        let mut later = Vec::new();
        for (at, kept) in new.into_iter().enumerate() {
            if at < ran {
                self.kept.push(kept);
            } else if kept.defines.is_some() {
                later.push(kept);
            }
        }
        let ran = self.kept.len();
        self.kept.extend(later);
        for shorter in [ran, before] {
            let texts: Vec<_> = self.kept.iter().map(|kept| kept.text.as_str()).collect();
            let whole = self.load(texts.join("\n"));
            if whole.is_ok_and(|program| self.checked(&program).is_ok()) {
                return;
            }
            self.kept.truncate(shorter);
        }
    }

    fn load(&self, text: String) -> Result<Program, String> {
        *self.files.text.borrow_mut() = text;
        crate::loader::load(&self.files.entry, &self.files)
    }

    /// Hands over what linked modules have sent since: a timer that went off.
    pub fn hear(&self) -> Result<(), String> {
        interpreter::drain(&self.env).map(|_| ())
    }

    /// Signalled when a module has sent something.
    pub fn wakeup(&self) -> Arc<Wakeup> {
        self.env.wakeup()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        interpreter::close(&self.env);
    }
}

fn parsed(text: &str) -> Result<(Lexed, Program), crate::span::Located> {
    let lexed = tokenize(text)?;
    let program = crate::parser::parse(&lexed)?;
    Ok((lexed, program))
}

struct Entry {
    /// What is run for it.
    text: String,
    statements: Vec<Kept>,
    /// Whether it is only a value: `1 + 2` is no statement, and is read as
    /// `value = (1 + 2)`, a line above it and a line below.
    is_value: bool,
}

/// A message whose place is in `file`, the session's text, with the place in `entry`,
/// which stands after `lines` lines of it.
fn in_entry(message: String, file: &str, entry: &str, lines: usize) -> String {
    let Some((said, block)) = message.rsplit_once(&format!("\n --> {file}:")) else {
        return message;
    };
    let mut place = block.split(['\n', ':']).map_while(|part| part.parse().ok());
    let (Some(line), Some(column)) = (place.next(), place.next()) else {
        return message;
    };
    match usize::checked_sub(line, lines) {
        // The line put above a value: the whole entry is what failed.
        Some(0) => said.to_string(),
        Some(line) => {
            let above: usize = entry
                .split_inclusive('\n')
                .take(line - 1)
                .map(|l| l.chars().count())
                .sum();
            at_entry(entry, Some((above + column - 1) as u32), said)
        }
        None => message,
    }
}

fn split(entry: &str) -> Result<Entry, String> {
    const BEFORE: &str = "value = (\n";
    let (text, program, is_value) = match parsed(entry) {
        Ok((_, program)) => (entry.to_string(), program, false),
        Err(statement) => {
            let text = format!("{BEFORE}{entry}\n)");
            match parsed(&text) {
                Ok((_, program)) if program.statements.len() == 1 => (text, program, true),
                Ok(_) => return Err(at_entry(entry, statement.at, &statement.msg)),
                // Neither. Say what is wrong with what it looks most like:
                // the one that was read further.
                Err(value) => {
                    let before = BEFORE.chars().count() as u32;
                    let value_at = value.at.map(|at| at.saturating_sub(before));
                    let (at, msg) = match value_at > statement.at && value_at < Some(length(entry))
                    {
                        true => (value_at, &value.msg),
                        false => (statement.at, &statement.msg),
                    };
                    return Err(at_entry(entry, at, msg));
                }
            }
        }
    };
    let chars: Vec<char> = text.chars().collect();
    let mut kept = Vec::new();
    for (at, statement) in program.statements.iter().enumerate() {
        let start = if at == 0 {
            0
        } else {
            program.starts[at] as usize
        };
        let next = program.starts.get(at + 1);
        let end = next.map_or(chars.len(), |next| *next as usize);
        let own: String = chars[start..end].iter().collect();
        kept.push(Kept {
            // Without the comma that only parted it from the next.
            text: own.trim_end_matches([' ', '\n', ',']).to_string(),
            defines: match statement {
                Stmt::HandlerDef { class_name, .. } => Some(Defines::Handler(class_name.clone())),
                Stmt::TypeDef { name, .. } => Some(Defines::Type(name.clone())),
                _ => None,
            },
        });
    }
    Ok(Entry {
        text,
        statements: kept,
        is_value,
    })
}

fn length(text: &str) -> u32 {
    text.chars().count() as u32
}

fn at_entry(entry: &str, at: Option<u32>, msg: &str) -> String {
    crate::span::render(entry, "session", at, msg)
}

/// A value as a program writes it.
pub fn spelled(value: &Value) -> String {
    let text = |text: &str| {
        let mut out = String::from("\"");
        for c in text.chars() {
            match c {
                '"' | '\\' | '$' => out.extend(['\\', c]),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    match value {
        Value::Str(value) => text(value),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(spelled).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(fields) => {
            let mut class = "";
            let mut said = Vec::new();
            for (name, value) in fields.iter() {
                match value {
                    Value::Str(name_of) if name == "_class" => class = name_of,
                    value if is_name(name) => {
                        said.push(format!("{name} = {}", spelled(value)));
                    }
                    value => said.push(format!("{} = {}", text(name), spelled(value))),
                }
            }
            match (class.is_empty(), said.is_empty()) {
                (true, true) => "{}".to_string(),
                (false, true) => class.to_string(),
                (true, false) => format!("{{ {} }}", said.join(", ")),
                (false, false) => format!("{class} {{ {} }}", said.join(", ")),
            }
        }
        other => other.to_string(),
    }
}

/// Whether `text` is a name as it stands, or has to be quoted.
fn is_name(text: &str) -> bool {
    let tokens = tokenize(text).map(|lexed| lexed.tokens);
    matches!(tokens.as_deref(), Ok([Token::Ident(name), ..]) if name == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session::new(&std::env::temp_dir())
    }

    /// Each entry with what it shows, or the start of its error.
    fn holds(entries: &[(&str, &str)]) {
        let mut session = session();
        for (entry, wanted) in entries {
            let shown = match session.enter(entry) {
                Ok(Some(value)) => spelled(&value),
                Ok(None) => String::new(),
                Err(message) => format!("error: {message}"),
            };
            match wanted.strip_prefix("error: ") {
                Some(_) => assert!(shown.starts_with(wanted), "{entry}: {shown}"),
                None => assert_eq!(shown, *wanted, "{entry}"),
            }
        }
    }

    #[test]
    fn a_name_lasts_and_a_value_is_shown() {
        holds(&[
            ("x = 2", ""),
            ("x + 1", "3"),
            ("x = x * 10", ""),
            ("x", "20"),
            ("y = 1, z = \"a$x\" | both", ""),
            ("[y, z, null, true] | shown", "[1, \"a20\", null, true]"),
            (
                "{ a = 1, \"b c\" = \"q\\\"\\$\" }",
                "{ a = 1, \"b c\" = \"q\\\"\\$\" }",
            ),
            ("Point { x = 1 }", "Point { x = 1 }"),
            ("x != 3", "true"),
            ("loop i over [1, 2]\n    x += i\n", ""),
            ("x", "23"),
        ]);
    }

    #[test]
    fn an_error_leaves_what_was_there() {
        holds(&[
            ("x = 1", ""),
            (
                "x = nope",
                "error: undefined variable 'nope' [undefined-variable]",
            ),
            ("x", "1"),
            ("x = \"text\"", "error: 'x' holds a Number"),
            ("a = 5, assert x = 2, b = 6", "error: assertion failed"),
            ("a", "5"),
            ("b", "error: undefined variable 'b'"),
            ("y = 1\nx = \"text\"", "error: 'x' holds a Number"),
            ("x = = 2", "error: "),
            ("1 +", "error: "),
            ("x", "1"),
        ]);
    }

    #[test]
    fn an_error_points_into_what_was_typed() {
        let mut session = session();
        session.enter("x = 1\nGo =>\n    return Went\n").unwrap();
        for (entry, wanted) in [
            ("1 / 0", "division by zero"),
            (
                "y = 1, assert x = 2",
                "assertion failed\n --> session:1:8\n  |\n1 | y = 1, assert x = 2\n  |        ^",
            ),
            (
                "z = 1\nz = 1 / 0",
                "division by zero\n --> session:2:1\n  |\n2 | z = 1 / 0\n  | ^",
            ),
            (
                "x + nope",
                "undefined variable 'nope' [undefined-variable]\n --> session:1:5\n  |\n1 | x + nope\n  |     ^",
            ),
        ] {
            assert_eq!(session.enter(entry), Err(wanted.to_string()), "{entry}");
        }
    }

    #[test]
    fn a_handler_can_be_given_again() {
        holds(&[
            ("n = 0", ""),
            (
                "Add { by ∈ Number } =>\n    n = n + by\n    return Added { n = n }\n",
                "",
            ),
            ("send Add { by = 2 } to this", "Added { n = 2 }"),
            ("send Add { by = 2 } to this get r", ""),
            ("r.n", "4"),
            ("Add { by ∈ Number } => return Less { n = n - by }", ""),
            ("send Add { by = 1 } to this", "Less { n = 3 }"),
            ("n", "4"),
            ("type T = { a ∈ Number }", ""),
            ("type T = { a ∈ String }", ""),
            ("{ a = \"x\" } ∈ T", "true"),
            (
                "send Nobody to this",
                "error: no handler named 'Nobody' is defined for `to this` [unknown-handler]",
            ),
            // Defined in an entry that fails: it is defined all the same.
            (
                "Later => return Seven\nassert false",
                "error: assertion failed",
            ),
            ("send Later to this", "Seven"),
        ]);
    }

    #[test]
    fn a_linked_file_keeps_what_it_holds() {
        let dir = std::env::temp_dir().join(format!("code-repl-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("count.code"),
            "n = 0\nCount =>\n    n += 1\n    return Counted { n = n }\n",
        )
        .unwrap();
        let mut session = Session::new(&dir);
        let mut enter = |entry: &str| session.enter(entry).map(|v| v.map(|v| spelled(&v)));
        assert_eq!(enter("link \"count.code\" as count"), Ok(None));
        for wanted in ["1", "2", "3"] {
            assert_eq!(
                enter("send Count to count"),
                Ok(Some(format!("Counted {{ n = {wanted} }}")))
            );
        }
        assert!(enter("link \"missing.code\"").is_err());
        assert_eq!(
            enter("send Count to count"),
            Ok(Some("Counted { n = 4 }".to_string()))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
