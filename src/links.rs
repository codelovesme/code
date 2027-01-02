// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Who each `to …` is for.
//!
//! `this` is the file it is written in and `base` those that link it, which
//! only an `emit` reaches. A name is the file's that links something by it, so
//! two files may give one name to two things: it is looked for among what the
//! file it is written in links, and then among that file's variables.
//!
//! One that is a `.code` file's is written into the program as the file it is
//! (`EmitTarget::File`). Everything else that reads a program knows a native
//! module by its name alone. So where a name would be taken for another file's
//! module, that module is given a name of its own here (`json.2`, the name and
//! the file's number, which no name can be written as), wherever its file
//! writes it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::ast::{EmitResult, EmitTarget, Expr, Field, FieldKey, Program, Stmt, ToFile};

/// What a module or a handler is called in its file, from the name it is told
/// apart by (see `apart.rs` for a handler's).
pub fn written(name: &str) -> &str {
    name.split_once('.').map_or(name, |(written, _)| written)
}

/// What a name after a `to` is for.
#[derive(Clone, Copy, PartialEq)]
enum Linked {
    /// The module linked by it in the file with this number.
    Module(usize),
    /// The `.code` file with this number.
    File(usize),
}

/// The program's files, by their numbers.
#[derive(Default)]
struct Files {
    /// The native modules each links: which one each name is.
    modules: BTreeMap<usize, BTreeMap<String, usize>>,
    /// The `.code` files each links by a name.
    files: HashMap<(usize, String), usize>,
    /// The files that link each.
    bases: HashMap<usize, BTreeSet<usize>>,
    /// The classes each handles.
    handles: HashSet<(usize, String)>,
}

impl Files {
    fn of(program: &Program) -> Files {
        let mut files = Files::default();
        files.gather(&program.statements, 0);
        files
    }

    fn gather(&mut self, statements: &[Stmt], file: usize) {
        for statement in statements {
            match statement {
                Stmt::ImportNative { alias, module, .. } => {
                    let own = self.modules.entry(file).or_default();
                    own.insert(alias.clone(), *module);
                }
                Stmt::Link {
                    alias,
                    opened: Some(of),
                    ..
                } => self.linked_by(file, alias, *of),
                Stmt::Import {
                    alias,
                    body,
                    file: of,
                    ..
                } => {
                    self.linked_by(file, alias, *of);
                    self.gather(body, *of);
                }
                Stmt::HandlerDef { class_name, .. } => {
                    self.handles.insert((file, class_name.clone()));
                }
                _ => {}
            }
        }
    }

    fn linked_by(&mut self, file: usize, alias: &Option<String>, of: usize) {
        self.bases.entry(of).or_default().insert(file);
        if let Some(alias) = alias {
            self.files.insert((file, alias.clone()), of);
        }
    }

    /// What `name` is for, written in `file`. `None` for a variable, and for a
    /// name that is nobody's.
    fn linked(&self, file: usize, name: &str) -> Option<Linked> {
        let modules = self.modules.get(&file);
        if modules.is_some_and(|own| own.contains_key(name)) {
            return Some(Linked::Module(file));
        }
        let of = self.files.get(&(file, name.to_string()))?;
        Some(Linked::File(*of))
    }

    /// `to`, as it is written, for `file`, where a `class` is sent to it.
    fn target(&self, file: usize, to: String, class: Option<&str>) -> EmitTarget {
        let handler = class.filter(|class| self.handles.contains(&(file, class.to_string())));
        let handler = handler.map(str::to_string);
        EmitTarget::File(ToFile { file, to, handler })
    }
}

/// Writes an `emit … to base` once for each file that links `file` and takes
/// what is emitted. Expressions change nothing, so it is the same particle. One
/// that nobody takes stays as it is, and so does the main file's own: that is
/// for who links the whole program, if it is a module.
fn up((statements, starts): (&mut Vec<Stmt>, &mut Vec<u32>), file: usize, files: &Files) {
    let whole = starts.len() == statements.len();
    for at in (0..statements.len()).rev() {
        match &mut statements[at] {
            Stmt::If { body, .. }
            | Stmt::Loop { body, .. }
            | Stmt::OnFailure { body, .. }
            | Stmt::HandlerDef { body, .. } => {
                up((&mut body.statements, &mut body.starts), file, files)
            }
            Stmt::Import { body, file, .. } => {
                up((&mut body.statements, &mut body.starts), *file, files)
            }
            Stmt::Emit {
                particle,
                target: Some(EmitTarget::Base),
                span,
            } => {
                let class = crate::entry::class_sent(particle);
                let bases = files.bases.get(&file).into_iter().flatten();
                let mut each: Vec<Stmt> = bases
                    .map(|base| files.target(*base, "base".to_string(), class))
                    .filter(|to| class.is_none() || to.handler(particle).is_some())
                    .map(|to| Stmt::Emit {
                        particle: particle.clone(),
                        target: Some(to),
                        span: *span,
                    })
                    .collect();
                if each.is_empty() {
                    continue;
                }
                if file == 0 {
                    each.push(statements[at].clone());
                }
                if whole {
                    let start = starts[at];
                    starts.splice(at..=at, each.iter().map(|_| start));
                }
                statements.splice(at..=at, each);
            }
            _ => {}
        }
    }
}

/// `program`, settled. One the loader put together is already, and an `emit …
/// to base` in it is one that no file takes, or the main file's for outside:
/// settled again, that one would be heard twice. A program of one file, which
/// is what there is without the loader, has nobody to settle it for.
pub fn settled(program: &Program) -> Cow<'_, Program> {
    fn is(statements: &[Stmt]) -> bool {
        statements.iter().all(|statement| match statement {
            Stmt::Send { target, .. }
            | Stmt::Emit {
                target: Some(target),
                ..
            } => !matches!(target, EmitTarget::This),
            Stmt::Import { body, .. } => is(body),
            Stmt::If { body, .. }
            | Stmt::Loop { body, .. }
            | Stmt::OnFailure { body, .. }
            | Stmt::HandlerDef { body, .. } => is(body),
            _ => true,
        })
    }
    if is(&program.statements) {
        return Cow::Borrowed(program);
    }
    let mut program = program.clone();
    settle(&mut program);
    Cow::Owned(program)
}

/// Finds out who each `send` and `emit` is for, and gives each module a name
/// no other has, wherever one name would be two's.
pub fn settle(program: &mut Program) {
    let files = Files::of(program);
    up((&mut program.statements, &mut program.starts), 0, &files);
    // The names that are written for no module: taken for one otherwise.
    let mut others = HashSet::new();
    each_file(&mut program.statements, 0, &mut |statements, file| {
        each_target(statements, &mut |target, class| {
            let (file, to) = match target {
                EmitTarget::This => (file, "this".to_string()),
                EmitTarget::Module(name) => match files.linked(file, name) {
                    Some(Linked::File(file)) => (file, std::mem::take(name)),
                    Some(Linked::Module(_)) => return,
                    None => {
                        others.insert(name.clone());
                        return;
                    }
                },
                EmitTarget::Base | EmitTarget::Core | EmitTarget::File(_) => return,
            };
            *target = files.target(file, to, class);
        });
    });
    let mut renamed: BTreeMap<(usize, String), String> = BTreeMap::new();
    let mut taken = HashMap::new();
    for (file, names) in &files.modules {
        for (name, module) in names {
            // The first keeps its name: the main file's, if it links one.
            if others.contains(name) || taken.entry(name).or_insert(module) != &module {
                renamed.insert((*file, name.clone()), format!("{name}.{file}"));
            }
        }
    }
    if renamed.is_empty() {
        return;
    }
    each_file(&mut program.statements, 0, &mut |statements, file| {
        each_target(statements, &mut |target, _| {
            let EmitTarget::Module(name) = target else {
                return;
            };
            if let Some(new) = renamed.get(&(file, name.clone())) {
                name.clone_from(new);
            }
        });
        if files.modules.contains_key(&file) {
            let mut rename = |name: &mut String| {
                if let Some(new) = renamed.get(&(file, name.clone())) {
                    name.clone_from(new);
                }
            };
            statements
                .iter_mut()
                .for_each(|one| names(one, &mut rename));
        }
    });
}

/// What `file` can call each `.code` file of `program`, by that file's number:
/// `this`, or the name of a link.
pub(crate) fn in_reach(program: &Program, file: usize) -> HashMap<usize, String> {
    let files = Files::of(program);
    let mut found = HashMap::from([(file, "this".to_string())]);
    let own = files.files.iter().filter(|((by, _), _)| *by == file);
    let mut own: Vec<(&String, usize)> = own.map(|((_, name), of)| (name, *of)).collect();
    own.sort_unstable();
    for (name, of) in own {
        found.entry(of).or_insert_with(|| name.clone());
    }
    found
}

/// `then` of each file's statements, and its number.
fn each_file(statements: &mut [Stmt], file: usize, then: &mut impl FnMut(&mut [Stmt], usize)) {
    then(statements, file);
    for statement in statements {
        if let Stmt::Import { body, file, .. } = statement {
            each_file(&mut body.statements, *file, then);
        }
    }
}

/// `then` of each target in one file, with the class of what is sent there,
/// where that is written out.
fn each_target(statements: &mut [Stmt], then: &mut dyn FnMut(&mut EmitTarget, Option<&str>)) {
    for statement in statements {
        match statement {
            Stmt::ImportNative { uses, .. } => {
                uses.iter_mut().for_each(|(_, mine)| then(mine, None))
            }
            Stmt::Send {
                particle, target, ..
            }
            | Stmt::Emit {
                particle,
                target: Some(target),
                ..
            } => then(target, crate::entry::class_sent(particle)),
            Stmt::If { body, .. }
            | Stmt::Loop { body, .. }
            | Stmt::OnFailure { body, .. }
            | Stmt::HandlerDef { body, .. } => each_target(&mut body.statements, then),
            _ => {}
        }
    }
}

/// `then` of each name `statement` gives or reads, but for one after a `to`
/// and those of a file it links.
fn names(statement: &mut Stmt, then: &mut impl FnMut(&mut String)) {
    fn bound(fields: &mut [Field], then: &mut impl FnMut(&mut String)) {
        fields.iter_mut().for_each(|field| then(&mut field.name));
    }
    match statement {
        Stmt::Assign { name, value, .. } => {
            then(name);
            read(value, then);
        }
        Stmt::LinkRuntime { alias, path, .. } => {
            then(alias);
            read(path, then);
        }
        Stmt::ImportNative { alias, .. } => then(alias),
        Stmt::Import { alias, .. } | Stmt::Link { alias, .. } => {
            alias.iter_mut().for_each(&mut *then)
        }
        Stmt::Return { value, .. } | Stmt::Assert(value) | Stmt::Unlink(value) => read(value, then),
        Stmt::Emit { particle, .. } => read(particle, then),
        Stmt::Send {
            particle, result, ..
        } => {
            read(particle, then);
            match result {
                Some(EmitResult::Whole(name)) => then(name),
                Some(EmitResult::Fields(fields)) => bound(fields, then),
                None => {}
            }
        }
        Stmt::If { condition, body } => {
            read(condition, then);
            body.statements.iter_mut().for_each(|one| names(one, then));
        }
        Stmt::Loop { over, body } => {
            if let Some(over) = over {
                over.key.iter_mut().for_each(&mut *then);
                then(&mut over.value);
                read(&mut over.iterable, then);
            }
            body.statements.iter_mut().for_each(|one| names(one, then));
        }
        Stmt::HandlerDef { fields, body, .. } | Stmt::OnFailure { fields, body, .. } => {
            bound(fields, then);
            body.statements.iter_mut().for_each(|one| names(one, then));
        }
        Stmt::Pass | Stmt::Continue | Stmt::Break | Stmt::TypeDef { .. } => {}
    }
}

fn read(expr: &mut Expr, then: &mut impl FnMut(&mut String)) {
    match expr {
        Expr::Ident(name) => then(name),
        Expr::Object(literal) => {
            for (key, value) in &mut literal.fields {
                if let FieldKey::Computed(key) = key {
                    read(key, then);
                }
                read(value, then);
            }
        }
        Expr::Array(parts) | Expr::Interpolated(parts) => {
            parts.iter_mut().for_each(|part| read(part, then))
        }
        Expr::Field(of, _)
        | Expr::LengthOf(of)
        | Expr::Unary(_, of)
        | Expr::Is(of, _)
        | Expr::Labelled(of, _) => read(of, then),
        Expr::Index(left, right) | Expr::Binary(left, _, right) => {
            read(left, then);
            read(right, then);
        }
        Expr::Slice { value, from, to } => {
            read(value, then);
            read(from, then);
            read(to, then);
        }
        Expr::SetAt { base, path, value } => {
            read(base, then);
            path.iter_mut().for_each(|key| read(key, then));
            read(value, then);
        }
        Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null => {}
    }
}
