// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A label holds while the program runs, too.
//!
//! A handler's field is held to its label on the way in (`entry.rs`). A name,
//! a part of one and a labelled field of an object are held to theirs here:
//! before a value is given to one, whatever of it is not sure to be in the
//! label is looked at, and what does not fit is an error at that place. The
//! name keeps the value it had.
//!
//! Both backends run a program this has gone over (`looked_at`): the part of
//! a value that has to be looked at is wrapped in `Expr::Labelled`. The part
//! is as small as it can be, so that `xs += x` looks at `x` and not at the
//! whole list again, and what is proven is not wrapped at all. What reads the
//! program after that (`kinds.rs`, `entry.rs`) may trust a label.
//!
//! A field of a `get { … }` list is not an expression, so the backends look
//! at its label themselves.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{BinOp, EmitResult, Expr, FieldKey, Held, Label, Program, Stmt, UnOp, ValueKind};
use crate::entry::{prove, Proof};
use crate::types::Types;
use crate::value::Value;

/// What the place `named` says it takes, up to what it was given instead: the
/// words the check before the run has for it.
pub fn expects(named: &str, label: &Label) -> String {
    let label = crate::ast::in_a_sentence(&label.spelling());
    format!("'{named}' expects {label}")
}

/// Why `value` is not taken by a place that `expects` a label it is not in.
/// `answer` is what a `get { … }` list is read from. Must answer as
/// `runtime.c`'s `code_held` does.
pub fn refusal(
    says: &str,
    named: &str,
    label: &Label,
    value: &Value,
    answer: Option<&Value>,
    types: &Types,
) -> String {
    let failed = |value: &Value| match value {
        Value::Object(fields) if crate::types::is_particle_of(value, "Exception") => fields
            .iter()
            .find(|(key, _)| key == "message")
            .and_then(|(_, message)| match message {
                Value::Str(text) => Some(text.to_string()),
                _ => None,
            }),
        _ => None,
    };
    if let Some(message) = answer.and_then(failed) {
        return format!("{says}, and the answer is an Exception: {message}");
    }
    if let Some(message) = failed(value) {
        return format!("{says}, and it is given an Exception: {message}");
    }
    match (value, types.fault(named, label, value)) {
        (Value::Null, _) => format!("{says}, and it is given null"),
        (_, Some(fault)) => format!("{says}, and {fault}"),
        (_, None) => format!(
            "{says}, and the {} it is given is not one",
            crate::interpreter::type_name(value)
        ),
    }
}

/// `program` as it is run: with every part of a value that has to be looked
/// at marked. The program itself when there is none.
pub fn looked_at(program: &Program) -> Cow<'_, Program> {
    // The marks are found by address, so in the copy they are put in.
    let mut copy = program.clone();
    let types = Types::of(program);
    let mut marks = HashMap::new();
    file(&copy.statements, &types, &mut marks);
    if marks.is_empty() {
        return Cow::Borrowed(program);
    }
    mark_all(&mut copy.statements, &marks);
    Cow::Owned(copy)
}

/// What is to be looked at, by the address of the expression.
type Marks = HashMap<usize, Vec<Rc<Held>>>;

/// The label in effect for each assignment, by the address of its value.
pub(crate) type InEffect<'a> = HashMap<usize, &'a Label>;

pub(crate) fn address(expr: &Expr) -> usize {
    expr as *const Expr as usize
}

fn file<'a>(statements: &'a [Stmt], types: &'a Types, marks: &mut Marks) {
    for statement in statements {
        if let Stmt::Import { body, .. } = statement {
            file(body, types, marks);
        }
    }
    let labels = labels(statements);
    let proof = prove(statements, types, false, Some(&labels), None);
    let mut look = Look {
        proof: &proof,
        labels: &labels,
        marks,
    };
    look.statements(statements, 0);
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name, body, ..
        } = statement
        {
            look.statements(body, proof.function(class_name));
        }
    }
}

/// Which label each assignment of one file is held to.
pub(crate) fn labels(statements: &[Stmt]) -> InEffect<'_> {
    begun(statements).labels
}

/// A visible name: the label written on it, and the address of the value it
/// begins with, for one that an assignment begins.
type Begun<'a> = (Option<&'a Label>, Option<usize>);

/// What is known of each assignment of a file, by the address of its value.
#[derive(Default)]
pub(crate) struct Names<'a> {
    pub(crate) labels: InEffect<'a>,
    /// The value its name begins with: two of that name in blocks apart are
    /// not one.
    pub(crate) begins: HashMap<usize, usize>,
}

pub(crate) fn begun(statements: &[Stmt]) -> Names<'_> {
    let mut names = Names::default();
    let mut top = vec![HashMap::new()];
    in_effect(statements, &mut top, &mut names);
    for statement in statements {
        if let Stmt::HandlerDef { fields, body, .. } = statement {
            let own = fields
                .iter()
                .map(|field| (field.name.as_str(), (field.annotation.as_ref(), None)));
            let mut scopes = vec![top[0].clone(), own.collect()];
            in_effect(body, &mut scopes, &mut names);
        }
    }
    names
}

/// Which label each assignment in `statements` is held to: the one written
/// where its name begins. `scopes` has every visible name.
fn in_effect<'a>(
    statements: &'a [Stmt],
    scopes: &mut Vec<HashMap<&'a str, Begun<'a>>>,
    names: &mut Names<'a>,
) {
    for statement in statements {
        match statement {
            Stmt::Assign {
                name,
                annotation,
                value,
                ..
            } => {
                let seen = scopes
                    .iter_mut()
                    .rev()
                    .find_map(|s| s.get_mut(name.as_str()));
                let value = address(value);
                let (label, begins) = match seen {
                    Some((label, begins)) => {
                        *label = label.or(annotation.as_ref());
                        (*label, *begins)
                    }
                    None => {
                        let here = scopes.last_mut().expect("a scope");
                        let begun = (annotation.as_ref(), Some(value));
                        here.insert(name, begun);
                        begun
                    }
                };
                names.labels.extend(label.map(|label| (value, label)));
                names.begins.extend(begins.map(|begins| (value, begins)));
            }
            Stmt::If { body, .. } => {
                scopes.push(HashMap::new());
                in_effect(body, scopes, names);
                scopes.pop();
            }
            Stmt::Loop { over, body } => {
                let bound = over.iter().flat_map(|over| {
                    let key = over.key.iter();
                    key.chain([&over.value])
                        .map(|name| (name.as_str(), (None, None)))
                });
                scopes.push(bound.collect());
                in_effect(body, scopes, names);
                scopes.pop();
            }
            Stmt::OnFailure { fields, body, .. } => {
                let own = fields
                    .iter()
                    .map(|field| (field.name.as_str(), (field.annotation.as_ref(), None)));
                scopes.push(own.collect());
                in_effect(body, scopes, names);
                scopes.pop();
            }
            Stmt::Send {
                result: Some(result),
                ..
            } => {
                let here = scopes.last_mut().expect("a scope");
                match result {
                    EmitResult::Whole(name) => {
                        here.insert(name, (None, None));
                    }
                    EmitResult::Fields(fields) => {
                        for field in fields {
                            here.insert(&field.name, (field.annotation.as_ref(), None));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

struct Look<'p, 'a> {
    proof: &'p Proof<'a>,
    labels: &'p InEffect<'a>,
    marks: &'p mut Marks,
}

impl Look<'_, '_> {
    fn statements(&mut self, statements: &[Stmt], at: usize) {
        for statement in statements {
            if let Stmt::Assign { name, value, .. } = statement {
                if let Some(label) = self.labels.get(&address(value)).copied() {
                    self.given(value, label, name, at);
                }
            }
            statement.each_expr(&mut |expr| self.labelled_fields(expr, at));
            match statement {
                Stmt::If { body, .. } | Stmt::Loop { body, .. } | Stmt::OnFailure { body, .. } => {
                    self.statements(body, at)
                }
                _ => {}
            }
        }
    }

    /// The labelled fields of every object written in `expr`.
    fn labelled_fields(&mut self, expr: &Expr, at: usize) {
        if let Expr::Object(literal) = expr {
            for (field, label) in &literal.labels {
                let (key, value) = &literal.fields[*field];
                let named = key.as_literal().unwrap_or("field");
                self.given(value, label, named, at);
            }
        }
        expr.each_part(&mut |part| self.labelled_fields(part, at));
    }

    /// Marks what of `value`, given to the place `named` whose label is
    /// `label`, is not sure to be in it.
    fn given(&mut self, value: &Expr, label: &Label, named: &str, at: usize) {
        if self.proof.fits(value, label, at) {
            return;
        }
        let types = self.proof.types();
        let resolved = types.resolve(label);
        match (value, resolved) {
            (Expr::Object(literal), Label::Fields(fields) | Label::Open(fields)) => {
                let open = matches!(resolved, Label::Open(_));
                let taken = |(key, _): &(FieldKey, Expr)| match key.as_literal() {
                    Some(key) => {
                        open || key == "_class" || fields.iter().any(|(field, _)| field == key)
                    }
                    None => false,
                };
                let written = |name: &str| {
                    let mut all = literal.iter();
                    all.find(|(key, _)| key.as_literal() == Some(name))
                };
                let all_there = fields
                    .iter()
                    .all(|(name, label)| written(name).is_some() || types.admits_null(label));
                if literal.iter().all(taken) && all_there {
                    for (name, label) in fields {
                        if let Some((_, part)) = written(name) {
                            self.given(part, label, &format!("{named}.{name}"), at);
                        }
                    }
                    return;
                }
            }
            (Expr::Array(items), Label::ArrayOf(element)) => {
                for (place, item) in items.iter().enumerate() {
                    self.given(item, element, &format!("{named}[{place}]"), at);
                }
                return;
            }
            // Joining on to a list that is in its label already.
            (Expr::Binary(list, BinOp::Add, more), Label::ArrayOf(element))
                if self.proof.fits(list, label, at) =>
            {
                let mut takes = vec![Label::ArrayOf(element.clone())];
                takes.extend(one_more(element, types));
                let named = format!("{named}[length]");
                self.mark(more, &union(takes), expects(&named, element), &named);
                return;
            }
            (Expr::Binary(one, op, other), _) => {
                // A sum stays the number, a joined text the text, it was.
                let takes = match (op, types.kind_of(label)) {
                    (BinOp::Add, Some(ValueKind::Number)) => vec![ValueKind::Number],
                    (BinOp::Add, Some(ValueKind::String)) => vec![
                        ValueKind::String,
                        ValueKind::Number,
                        ValueKind::Boolean,
                        ValueKind::Null,
                    ],
                    _ => vec![],
                };
                let kind = |kind: ValueKind| Label::Named(kind.name().to_string());
                if let Some(first) = takes.first() {
                    if self.proof.fits(one, &kind(*first), at)
                        && self.proof.within(&kind(*first), label, 0)
                    {
                        let takes = union(takes.into_iter().map(kind).collect());
                        self.mark(other, &takes, expects(named, label), named);
                        return;
                    }
                }
            }
            (
                Expr::SetAt {
                    base,
                    path,
                    value: part,
                },
                _,
            ) if self.proof.fits(base, label, at) => {
                if let Some(label) = self.proof.part(label, path) {
                    let named = path.iter().fold(named.to_string(), |named, key| match key {
                        Expr::Str(field) => format!("{named}.{field}"),
                        Expr::Number(n) => format!("{named}[{n}]"),
                        Expr::Ident(name) => format!("{named}[{name}]"),
                        _ => format!("{named}[…]"),
                    });
                    self.given(part, &label, &named, at);
                    return;
                }
            }
            _ => {}
        }
        self.mark(value, label, expects(named, label), named);
    }

    fn mark(&mut self, value: &Expr, label: &Label, says: String, named: &str) {
        let held = Held {
            label: label.clone(),
            kind: self.proof.types().kind_of(label),
            says,
            named: named.to_string(),
            written: false,
        };
        let marks = self.marks.entry(address(value)).or_default();
        if !marks.iter().any(|mark| **mark == held) {
            marks.push(Rc::new(held));
        }
    }
}

/// What may be joined to a list of `element` as one more of it: all of
/// `element` but its lists, which `+` would take for more than one.
fn one_more(element: &Label, types: &Types) -> Option<Label> {
    match types.resolve(element) {
        Label::Union(members) => {
            let some: Vec<Label> = members.iter().filter_map(|m| one_more(m, types)).collect();
            (!some.is_empty()).then(|| union(some))
        }
        one if types.kind_of(one) == Some(ValueKind::Array) => None,
        _ => Some(element.clone()),
    }
}

fn union(mut members: Vec<Label>) -> Label {
    match members.len() {
        1 => members.remove(0),
        _ => Label::Union(members),
    }
}

fn mark_all(statements: &mut [Stmt], marks: &Marks) {
    for statement in statements {
        match statement {
            Stmt::Assign { value, .. }
            | Stmt::Return { value, .. }
            | Stmt::Assert(value)
            | Stmt::Unlink(value) => wrap(value, marks),
            Stmt::Send { particle, .. } | Stmt::Emit { particle, .. } => wrap(particle, marks),
            Stmt::LinkRuntime { path, .. } => wrap(path, marks),
            Stmt::If { condition, body } => {
                wrap(condition, marks);
                mark_all(&mut body.statements, marks);
            }
            Stmt::Loop { over, body } => {
                if let Some(over) = over {
                    wrap(&mut over.iterable, marks);
                }
                mark_all(&mut body.statements, marks);
            }
            Stmt::HandlerDef { body, .. }
            | Stmt::OnFailure { body, .. }
            | Stmt::Import { body, .. } => mark_all(&mut body.statements, marks),
            Stmt::Pass
            | Stmt::Continue
            | Stmt::Break
            | Stmt::Link { .. }
            | Stmt::ImportNative { .. }
            | Stmt::TypeDef { .. } => {}
        }
    }
}

/// Wraps the marked expressions in `expr`, the innermost first: an address is
/// good until what is at it moves.
fn wrap(expr: &mut Expr, marks: &Marks) {
    match expr {
        Expr::Object(literal) => {
            for (key, value) in &mut literal.fields {
                if let FieldKey::Computed(key) = key {
                    wrap(key, marks);
                }
                wrap(value, marks);
            }
        }
        Expr::Array(parts) | Expr::Interpolated(parts) => {
            parts.iter_mut().for_each(|part| wrap(part, marks))
        }
        Expr::Field(of, _)
        | Expr::LengthOf(of)
        | Expr::Unary(UnOp::Neg | UnOp::Not, of)
        | Expr::Is(of, _)
        | Expr::Labelled(of, _) => wrap(of, marks),
        Expr::Index(left, right) | Expr::Binary(left, _, right) => {
            wrap(left, marks);
            wrap(right, marks);
        }
        Expr::Slice { value, from, to } => {
            wrap(value, marks);
            wrap(from, marks);
            wrap(to, marks);
        }
        Expr::SetAt { base, path, value } => {
            wrap(base, marks);
            path.iter_mut().for_each(|key| wrap(key, marks));
            wrap(value, marks);
        }
        Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Ident(_) => {}
    }
    for held in marks.get(&address(expr)).into_iter().flatten() {
        let inner = std::mem::replace(expr, Expr::Null);
        *expr = Expr::Labelled(Box::new(inner), Rc::clone(held));
    }
}
