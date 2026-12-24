//! What `code check` doubts and never refuses: reads of a field that is not
//! there (#198), and a class that nothing has, one letter away from one that
//! something does (#224). Both are allowed and answer null or false, which is
//! how a slip in a name stays unseen.

use std::collections::{BTreeSet, HashMap};

use crate::ast::{EmitResult, Expr, FieldKey, IsTest, Label, LabelValue, Program, Span, Stmt};
use crate::diagnostics::{read_span, spelled, Contracts, Diagnostic, Severity};
use crate::span::Origin;
use crate::types::Types;

pub fn doubts(program: &Program, contracts: Option<&Contracts>, types: &Types) -> Vec<Diagnostic> {
    let mut classes = Classes::default();
    classes.had("Exception");
    let taken = contracts
        .into_iter()
        .flat_map(|contracts| contracts.values());
    for handler in taken
        .filter_map(|contract| contract.handlers.as_ref())
        .flatten()
    {
        classes.asked.insert(handler.name.clone());
        if let Some(class) = &handler.result_class {
            classes.had(class);
        }
    }
    gather(&program.statements, &mut classes);
    let mut look = Look {
        classes,
        absent: crate::entry::absent_reads(program, types),
        found: Vec::new(),
    };
    look.body(
        (&program.statements, &program.starts),
        program.origin.as_ref(),
        None,
    );
    look.found
}

/// The classes a program has to do with.
#[derive(Default)]
struct Classes {
    /// Those a value may be found to have: what is built, answered or
    /// labelled.
    had: BTreeSet<String>,
    /// Those only ever asked of a handler. `Sent` is no slip for the `Send`
    /// that it answers.
    asked: BTreeSet<String>,
}

impl Classes {
    fn had(&mut self, class: &str) {
        self.had.insert(class.to_string());
    }
}

/// Every class the program gives a particle, or has a handler for.
fn gather(statements: &[Stmt], classes: &mut Classes) {
    fn built(expr: &Expr, classes: &mut Classes) {
        if let Expr::Object(literal) = expr {
            for (key, value) in literal {
                match (key, value) {
                    (FieldKey::Literal(key), Expr::Str(class)) if key == "_class" => {
                        classes.had(class);
                    }
                    _ => {}
                }
            }
        }
        // `x._class = "Name"`, and a class chosen from texts.
        if let Expr::SetAt { path, value, .. } = expr {
            if let (Some(Expr::Str(key)), Expr::Str(class)) = (path.last(), &**value) {
                if key == "_class" {
                    classes.had(class);
                }
            }
        }
        if let Expr::Is(_, IsTest::Label(label)) = expr {
            named(label, classes);
        }
        expr.each_part(&mut |part| built(part, classes));
    }
    for statement in statements {
        statement.each_expr(&mut |expr| match (statement, expr) {
            // Sent as it is written, with what is in it: nothing here ever
            // holds it.
            (Stmt::Emit { .. }, Expr::Object(_)) => {
                let mut sent = Classes::default();
                built(expr, &mut sent);
                classes.asked.append(&mut sent.had);
            }
            _ => built(expr, classes),
        });
        match statement {
            Stmt::HandlerDef {
                class_name,
                body,
                fields,
            } => {
                classes.asked.insert(class_name.clone());
                let labels = fields.iter().filter_map(|field| field.annotation.as_ref());
                labels.for_each(|label| named(label, classes));
                gather(body, classes);
            }
            Stmt::Assign {
                annotation: Some(label),
                ..
            }
            | Stmt::TypeDef { label, .. } => named(label, classes),
            Stmt::Import { body, .. } | Stmt::If { body, .. } | Stmt::Loop { body, .. } => {
                gather(body, classes)
            }
            _ => {}
        }
    }
}

/// The classes a label names: `{ _class ∈ "Greeting", … }`.
fn named(label: &Label, classes: &mut Classes) {
    match label {
        Label::Fields(fields) | Label::Open(fields) => {
            for (name, label) in fields {
                if name == "_class" {
                    texts(label, classes);
                }
                named(label, classes);
            }
        }
        Label::ArrayOf(inner) | Label::ObjectOf(inner) => named(inner, classes),
        Label::Union(members) => members.iter().for_each(|m| named(m, classes)),
        Label::Named(_) | Label::Value(_) => {}
    }
}

fn texts(label: &Label, classes: &mut Classes) {
    match label {
        Label::Value(LabelValue::Str(class)) => {
            classes.had(class);
        }
        Label::Union(members) => members.iter().for_each(|m| texts(m, classes)),
        _ => {}
    }
}

/// The one of `known` that `name` is a slip away from.
fn slip<'a>(name: &str, mut known: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    known.find(|known| is_slip(name, known))
}

/// One letter left out, added or changed, or two neighbours swapped, before
/// the end: `Sent` and `Send`, or `Device` and `Devices`, are two words.
fn is_slip(name: &str, known: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (name.chars().collect(), known.chars().collect());
    let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[same..], &b[same..]);
    if same + a.len().min(b.len()) < 4 || a.len() < 2 || b.len() < 2 {
        return false;
    }
    a[1..] == b[1..]
        || a[1..] == *b
        || *a == b[1..]
        || (a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..])
}

struct Look {
    classes: Classes,
    absent: HashMap<usize, Vec<String>>,
    found: Vec<Diagnostic>,
}

impl Look {
    fn body(
        &mut self,
        (statements, starts): (&[Stmt], &[u32]),
        origin: Option<&Origin>,
        handler: Option<&str>,
    ) {
        for (i, statement) in statements.iter().enumerate() {
            let place = starts.get(i).map(|start| Span::new(*start, u32::MAX));
            statement.each_expr(&mut |expr| self.expr(expr, origin, handler, place));
            match statement {
                Stmt::HandlerDef {
                    class_name, body, ..
                } => self.body((body, &body.starts), origin, Some(class_name)),
                Stmt::Import { body, origin, .. } => {
                    self.body((body, &body.starts), Some(origin), None)
                }
                Stmt::If { body, .. } | Stmt::Loop { body, .. } => {
                    self.body((body, &body.starts), origin, handler)
                }
                Stmt::Emit {
                    particle: Expr::Object(literal),
                    result: Some(EmitResult::Fields(fields)),
                    ..
                } => {
                    for field in fields {
                        let address = field as *const crate::ast::Field as usize;
                        let Some(there) = self.absent.remove(&address) else {
                            continue;
                        };
                        let class = match literal.first() {
                            Some((_, Expr::Str(class))) => class.as_str(),
                            _ => "",
                        };
                        let what = format!("what '{class}' answers");
                        self.missing(&what, &field.field, &there, origin, handler, field.span);
                    }
                }
                _ => {}
            }
        }
    }

    fn expr(
        &mut self,
        expr: &Expr,
        origin: Option<&Origin>,
        handler: Option<&str>,
        place: Option<Span>,
    ) {
        if let Some(there) = self.absent.remove(&(expr as *const Expr as usize)) {
            let read = match expr {
                Expr::Field(of, name) => Some((of, name)),
                Expr::Index(of, key) => match &**key {
                    Expr::Str(name) => Some((of, name)),
                    _ => None,
                },
                _ => None,
            };
            if let Some((of, name)) = read {
                let at = place.and_then(|place| read_span(origin, place, name));
                let what = format!("'{}'", spelled(of));
                self.missing(&what, name, &there, origin, handler, at);
            }
        }
        if let Expr::Is(_, IsTest::Class(name)) = expr {
            if !self.classes.had.contains(name) && !self.classes.asked.contains(name) {
                if let Some(near) = slip(name, self.classes.had.iter()).cloned() {
                    let at = place.and_then(|place| asked_span(origin, place, name));
                    let message = format!(
                        "nothing here is a '{name}' (try '{near}') — `is` is false for a class \
                         nobody has"
                    );
                    self.doubt(
                        "unknown-class",
                        message,
                        name,
                        Some(near),
                        origin,
                        handler,
                        at,
                    );
                }
            }
        }
        expr.each_part(&mut |part| self.expr(part, origin, handler, place));
    }

    fn missing(
        &mut self,
        what: &str,
        name: &str,
        there: &[String],
        origin: Option<&Origin>,
        handler: Option<&str>,
        at: Option<Span>,
    ) {
        let there = there.iter().map(String::as_str).filter(|n| *n != "_class");
        let near = crate::diagnostics::closest_name(name, there);
        let hint = match &near {
            Some(near) => format!(" (try '{near}')"),
            None => String::new(),
        };
        let message = format!("{what} never has a field '{name}'{hint} — it reads as null");
        self.doubt("absent-field", message, name, near, origin, handler, at);
    }

    #[allow(clippy::too_many_arguments)]
    fn doubt(
        &mut self,
        code: &'static str,
        message: String,
        name: &str,
        suggestion: Option<String>,
        origin: Option<&Origin>,
        handler: Option<&str>,
        span: Option<Span>,
    ) {
        self.found.push(Diagnostic {
            code,
            severity: Severity::Warning,
            message,
            handler: handler.map(str::to_owned),
            particle: None,
            target: None,
            field: (code == "absent-field").then(|| name.to_string()),
            expected: None,
            actual: Some(name.to_string()),
            suggestion,
            span,
            origin: origin.cloned(),
            declared_at: None,
            lacking: None,
        });
    }
}

/// Where the class `name` is asked for, in the statement at `place`: after
/// `is`, or `is not`.
fn asked_span(origin: Option<&Origin>, place: Span, name: &str) -> Option<Span> {
    use crate::lexer::Token;
    let lexed = crate::lexer::tokenize(&origin?.source).ok()?;
    let first = lexed.starts.partition_point(|at| *at < place.start);
    (first.max(1)..lexed.tokens.len())
        .find(|&i| {
            matches!(&lexed.tokens[i], Token::Ident(found) if found == name)
                && !matches!(lexed.tokens[i - 1], Token::Dot | Token::Equals)
        })
        .map(|i| Span::new(lexed.starts[i], lexed.ends[i]))
}

#[cfg(test)]
mod tests {
    use super::is_slip;

    #[test]
    fn a_slip_is_one_letter_and_not_another_word() {
        for (written, meant) in [
            ("Exeption", "Exception"),
            ("Excepption", "Exception"),
            ("Quotiant", "Quotient"),
            ("Quotinet", "Quotient"),
            ("quotient", "Quotient"),
        ] {
            assert!(is_slip(written, meant), "{written}");
        }
        for (one, other) in [
            ("Sent", "Send"),
            ("Closed", "Close"),
            ("Device", "Devices"),
            ("ChatMessage", "Message"),
            ("DeviceRemoved", "DeviceRevoked"),
            ("Ok", "On"),
        ] {
            assert!(!is_slip(one, other) && !is_slip(other, one), "{one}");
        }
    }
}
