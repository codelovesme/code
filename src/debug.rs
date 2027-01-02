// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What a debugger is told by a running program (`code-lsp --debug-adapter`).
//!
//! The interpreter asks a `Watcher` before every statement, and it is the
//! watcher that decides whether to stop: it answers when the program may go
//! on. A program nobody watches is compiled without the question, and runs as
//! it always has (`bytecode.rs`).

use std::cell::RefCell;
use std::rc::Rc;

use crate::ast::{Program, Stmt};
use crate::interpreter::Environment;
use crate::span::{Lines, Source};
use crate::value::Value;

/// A statement: its file, and where in it.
#[derive(Debug, Clone)]
pub struct Place {
    pub source: Rc<Source>,
    pub at: u32,
}

/// A handler that is running, or a file whose own statements are. The last is
/// the one that runs now; the one before it is where it was reached from.
#[derive(Debug, Clone)]
pub struct Frame {
    /// The class it answers; none for a file.
    pub handler: Option<Rc<str>>,
    /// What it was given.
    pub particle: Option<Value>,
    /// The statement it is at.
    pub place: Option<Place>,
    /// Its own names, once another runs above it.
    pub(crate) names: Vec<(String, Value)>,
    pub(crate) file: usize,
    /// The last `send` it made that has its answer.
    pub emitted: Option<Emitted>,
}

#[derive(Debug, Clone)]
pub struct Emitted {
    /// As a trace names it: `this`, `core`, `file:prices`, `module:console`.
    pub to: String,
    pub particle: Value,
    pub answer: Value,
}

pub trait Watcher {
    /// The last frame's statement is about to run.
    fn before(&self, frames: &Frames);
    /// It could not finish. In a handler the message becomes the
    /// `Exception` that it answers; elsewhere the file runs no further.
    fn failed(&self, frames: &Frames, message: &str);
}

/// The frames, and the names each can see.
pub struct Frames<'a> {
    pub all: &'a [Frame],
    env: &'a Environment,
}

impl Frames<'_> {
    /// The names of the `at`th frame that hold something, in the order the
    /// program introduces them: a handler's own, and its file's.
    pub fn names(&self, at: usize) -> Names {
        let frame = &self.all[at];
        let own = match at + 1 == self.all.len() {
            true => self.env.own_names(),
            false => frame.names.clone(),
        };
        Names {
            own,
            file: self.env.file_names(frame.file),
        }
    }
}

pub struct Names {
    /// Empty for a file, whose names are the file's.
    pub own: Vec<(String, Value)>,
    pub file: Vec<(String, Value)>,
}

pub(crate) struct Debugging {
    watcher: Box<dyn Watcher>,
    frames: RefCell<Vec<Frame>>,
}

impl Debugging {
    pub(crate) fn new(watcher: Box<dyn Watcher>) -> Self {
        Debugging {
            watcher,
            frames: RefCell::new(Vec::new()),
        }
    }

    /// A handler or a file starts. The one that reached it keeps what its
    /// names hold: they are out of sight until this one ends.
    pub(crate) fn enter(
        &self,
        handler: Option<&str>,
        particle: Option<&Value>,
        file: usize,
        env: &Environment,
    ) {
        let mut frames = self.frames.borrow_mut();
        if let Some(caller) = frames.last_mut() {
            caller.names = env.own_names();
        }
        frames.push(Frame {
            handler: handler.map(Rc::from),
            particle: particle.cloned(),
            place: None,
            names: Vec::new(),
            file,
            emitted: None,
        });
    }

    pub(crate) fn leave(&self) {
        self.frames.borrow_mut().pop();
    }

    pub(crate) fn before(&self, place: Place, env: &Environment) {
        if let Some(frame) = self.frames.borrow_mut().last_mut() {
            frame.place = Some(place);
        }
        self.watcher.before(&Frames {
            all: &self.frames.borrow(),
            env,
        });
    }

    pub(crate) fn failed(&self, message: &str, env: &Environment) {
        self.watcher.failed(
            &Frames {
                all: &self.frames.borrow(),
                env,
            },
            message,
        );
    }

    pub(crate) fn emitted(&self, emitted: Emitted) {
        if let Some(frame) = self.frames.borrow_mut().last_mut() {
            frame.emitted = Some(emitted);
        }
    }
}

/// Where each statement of a file starts, and on which line: where a program
/// can stop.
pub fn starts(text: &str) -> Result<Vec<(usize, u32)>, String> {
    fn collect(statements: &[Stmt], starts: &[u32], found: &mut Vec<u32>) {
        for (statement, start) in statements.iter().zip(starts) {
            // Nothing runs where these two stand.
            if !matches!(statement, Stmt::TypeDef { .. } | Stmt::HandlerDef { .. }) {
                found.push(*start);
            }
            if let Stmt::HandlerDef { body, .. }
            | Stmt::If { body, .. }
            | Stmt::Loop { body, .. }
            | Stmt::OnFailure { body, .. } = statement
            {
                collect(&body.statements, &body.starts, found);
            }
        }
    }
    let program = parsed(text)?;
    let mut starts = Vec::new();
    collect(&program.statements, &program.starts, &mut starts);
    let lines = Lines::new(text);
    Ok(starts
        .into_iter()
        .map(|start| (lines.line_col(start).0, start))
        .collect())
}

/// The lines of a file that a statement starts on, in their order.
pub fn lines(text: &str) -> Result<Vec<usize>, String> {
    let mut lines: Vec<_> = starts(text)?.into_iter().map(|(line, _)| line).collect();
    lines.sort_unstable();
    lines.dedup();
    Ok(lines)
}

/// The `type`s a file defines, each as it is written.
pub fn types(text: &str) -> Vec<String> {
    let Ok(program) = parsed(text) else {
        return Vec::new();
    };
    let chars: Vec<char> = text.chars().collect();
    let ends = program.starts.iter().skip(1).map(|next| *next as usize);
    let ends = ends.chain([chars.len()]);
    let statements = program.statements.iter().zip(&program.starts).zip(ends);
    statements
        .filter(|((statement, _), _)| matches!(statement, Stmt::TypeDef { .. }))
        .map(|((_, start), end)| chars[*start as usize..end].iter().collect())
        .collect()
}

fn parsed(text: &str) -> Result<Program, String> {
    let lexed = crate::lexer::tokenize(text).map_err(|error| error.msg)?;
    crate::parser::parse(&lexed).map_err(|error| error.msg)
}
