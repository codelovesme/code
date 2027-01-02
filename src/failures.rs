// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! How a failure is taken, and where it goes when nobody takes it.
//!
//! A handler that cannot go on answers an `Exception`, and so does a module.
//! Whoever emitted takes it by asking, in the lines straight under the emit:
//!
//! ```text
//! send Find { id = 1 } to this get r
//! if r ∈ Missing, return Refused
//! if r ∈ Exception, return Failed { why = r.message }
//! ```
//!
//! Those lines are the emit's group. Any other line ends it. With no question
//! about `Exception` in it, a failure is no answer: it goes up from the emit,
//! to the handler's own last `Exception … =>`, or else to whoever emitted to
//! that handler, and at the top to the program's `Exception … =>`.

use crate::ast::{Body, EmitResult, Expr, IsTest, Label, LabelValue, Program, Stmt, ValueKind};

/// The type of every failure, whoever it comes from: what is returned, what
/// is asked for under an emit, and what an `Exception … =>` takes. What a
/// failure has besides is not known, so it is open.
pub(crate) fn exception() -> Label {
    let kind = |kind: ValueKind| Label::Named(kind.name().to_string());
    let maybe = || Label::Union(vec![kind(ValueKind::String), kind(ValueKind::Null)]);
    let class = Label::Value(LabelValue::Str("Exception".to_string()));
    Label::Open(vec![
        ("_class".to_string(), class),
        ("message".to_string(), kind(ValueKind::String)),
        ("source".to_string(), maybe()),
        (
            "innerException".to_string(),
            Label::Named("Any".to_string()),
        ),
        ("at".to_string(), maybe()),
        ("handler".to_string(), maybe()),
    ])
}

/// Marks each emit whose group asks about `Exception` (`Stmt::Send::asked`).
pub(crate) fn mark(program: &mut Program) {
    statements(&mut program.statements);
}

fn body(body: &mut Body) {
    statements(&mut body.statements);
}

fn statements(all: &mut [Stmt]) {
    for at in 0..all.len() {
        let (before, after) = all.split_at_mut(at + 1);
        match &mut before[at] {
            Stmt::Send {
                result: Some(EmitResult::Whole(name)),
                asked,
                ..
            } => {
                *asked = after
                    .iter()
                    .map_while(|line| asks(line, name))
                    .any(|failure| failure);
            }
            Stmt::If { body: under, .. }
            | Stmt::Loop { body: under, .. }
            | Stmt::HandlerDef { body: under, .. }
            | Stmt::OnFailure { body: under, .. } => body(under),
            _ => {}
        }
    }
}

/// Whether a line is of the group of an emit answered in `name`: `None` where
/// it asks nothing of what class that is, else whether it asks about
/// `Exception`.
fn asks(line: &Stmt, name: &str) -> Option<bool> {
    let asked = match line {
        Stmt::If { condition, .. } => condition,
        Stmt::Assert(asked) => asked,
        Stmt::Assign { value, .. } | Stmt::Return { value, .. } => value,
        _ => return None,
    };
    let mut found = None;
    questions(asked, name, &mut |test| {
        let failure = match test {
            IsTest::Class(class) => class == "Exception",
            IsTest::Label(label) => names_failure(label),
            IsTest::Kind(_) => return,
        };
        found = Some(found.unwrap_or(false) || failure);
    });
    found
}

fn questions<'a>(asked: &'a Expr, name: &str, see: &mut impl FnMut(&'a IsTest)) {
    if let Expr::Is(of, test) = asked {
        if matches!(&**of, Expr::Ident(it) if it == name) {
            see(test);
        }
    }
    // `each_part` takes a closure of its own at every level.
    let mut parts = Vec::new();
    asked.each_part(&mut |part| parts.push(part));
    for part in parts {
        questions(part, name, see);
    }
}

fn names_failure(label: &Label) -> bool {
    match label {
        Label::Named(name) => name == "Exception",
        Label::Union(members) => members.iter().any(names_failure),
        _ => false,
    }
}
