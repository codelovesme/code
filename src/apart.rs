// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Several files may handle one class: an `emit` reaches them all, and a
//! `send` the one of the file it names.
//!
//! Everything else that reads a program knows a handler by its class. So where
//! a class is handled in more than one file, each of those handlers is given a
//! name of its own first (`Cooked.2`, the class and the file's number, which no
//! class can be written as), and what is said here is which of them is meant.
//! A program where every class has one handler goes through untouched.

use crate::ast::{EmitTarget, Program, Stmt};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

/// One of the handlers of a class that has several.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub file: usize,
    /// The name it has instead of its class.
    pub key: String,
}

/// The classes handled in more than one file.
#[derive(Debug, Clone, Default)]
pub struct Apart {
    /// By class, its handlers in the order they hear an event: a file's links
    /// before the file, so the main file's is last.
    pub shared: BTreeMap<String, Vec<Place>>,
    /// The handlers each file has: the class, and the handler's name.
    handled: HashMap<usize, BTreeMap<String, String>>,
}

impl Apart {
    pub fn of(program: &Program) -> Apart {
        let mut apart = Apart::default();
        gather(&program.statements, 0, &mut apart);
        apart.shared.retain(|_, places| {
            let files: HashSet<usize> = places.iter().map(|place| place.file).collect();
            files.len() > 1
        });
        for (class, places) in &apart.shared {
            for place in places {
                let own = apart.handled.entry(place.file).or_default();
                own.insert(class.clone(), place.key.clone());
            }
        }
        apart
    }

    /// The handler `file` has for `class`, by its name: who a `send` to that
    /// file is for.
    pub fn of_file(&self, file: usize, class: &str) -> Option<&str> {
        self.handled.get(&file)?.get(class).map(String::as_str)
    }

    /// Every class `file` handles, with its handler.
    pub fn handled(&self, file: usize) -> impl Iterator<Item = (&str, &str)> {
        let own = self.handled.get(&file).into_iter().flatten();
        own.map(|(class, key)| (class.as_str(), key.as_str()))
    }

    /// Whether every handler there is is `file`'s.
    pub fn only(&self, file: usize) -> bool {
        self.handled.keys().all(|one| *one == file)
    }

    /// The files that handle `class`.
    pub fn files_of<'a>(&'a self, class: &'a str) -> impl Iterator<Item = usize> + 'a {
        let handles = move |(file, own): (&usize, &BTreeMap<String, String>)| {
            own.contains_key(class).then_some(*file)
        };
        self.handled.iter().filter_map(handles)
    }

    /// The one that answers what comes from outside the program: the main
    /// file's, or else the first.
    pub fn first(&self, class: &str) -> Option<&Place> {
        let places = self.shared.get(class)?;
        let main = places.iter().find(|one| one.file == 0);
        main.or(places.first())
    }
}

fn gather(statements: &[Stmt], file: usize, apart: &mut Apart) {
    for statement in statements {
        if let Stmt::Import { body, file: of, .. } = statement {
            gather(body, *of, apart);
        }
    }
    for statement in statements {
        if let Stmt::HandlerDef { class_name, .. } = statement {
            let key = format!("{class_name}.{file}");
            let places = apart.shared.entry(class_name.clone()).or_default();
            places.push(Place { file, key });
            let own = apart.handled.entry(file).or_default();
            own.insert(class_name.clone(), class_name.clone());
        }
    }
}

/// `program` with every handler of a shared class under its own name, and who
/// each `send` and `emit` is for found out (`links::settle`), if it was not.
pub fn named<'a>(program: &'a Program, apart: &Apart) -> Cow<'a, Program> {
    fn rename(statements: &mut [Stmt], file: usize, apart: &Apart) {
        for statement in statements {
            match statement {
                Stmt::Import { body, file, .. } => rename(&mut body.statements, *file, apart),
                Stmt::HandlerDef {
                    class_name, body, ..
                } => {
                    if let Some(key) = apart.of_file(file, class_name) {
                        *class_name = key.to_string();
                    }
                    rename(&mut body.statements, file, apart);
                }
                Stmt::If { body, .. } | Stmt::Loop { body, .. } | Stmt::OnFailure { body, .. } => {
                    rename(&mut body.statements, file, apart)
                }
                Stmt::Send {
                    target: EmitTarget::File(to),
                    ..
                }
                | Stmt::Emit {
                    target: Some(EmitTarget::File(to)),
                    ..
                } => {
                    let own = to.handler.as_deref();
                    let key = own.and_then(|class| apart.of_file(to.file, class));
                    if let Some(key) = key.map(str::to_string) {
                        to.handler = Some(key);
                    }
                }
                _ => {}
            }
        }
    }
    let settled = crate::links::settled(program);
    if apart.shared.is_empty() {
        return settled;
    }
    let mut program = settled.into_owned();
    rename(&mut program.statements, 0, apart);
    Cow::Owned(program)
}
