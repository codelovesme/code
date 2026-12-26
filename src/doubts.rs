// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! What `code check` finds by following values through a file, beside what
//! labels and contracts say: an operation that cannot succeed (#216) and a
//! value that may be null where null cannot be (`unasked`), which are errors,
//! and four doubts, which never refuse a program. Those are a field
//! that is not there (#198), a class that nothing has, one letter away from
//! one that something does (#224), a change to a copy nobody reads (#200), and
//! a question that a handler's own label has answered. All four are allowed
//! and do nothing, or answer null or false, which is how the slip stays unseen.

mod unasked;

use std::collections::{BTreeSet, HashMap};

use crate::ast::{
    in_a_sentence, BinOp, EmitResult, EmitTarget, Expr, FieldKey, IsTest, Label, LabelValue,
    LoopOver, Program, Span, Stmt, UnOp, ValueKind,
};
use crate::diagnostics::{
    closest_name, read_span, spelled, unnamed_by, Contracts, Diagnostic, Handlers, How, Lacking,
    ModuleContract, Place, Severity,
};
use crate::entry::{joins, own_class, prove, Entries, Proof};
use crate::lacks::{class_of, lacks as lacking, member_lacks, members, Lack};
use crate::lexer::Token;
use crate::span::Origin;
use crate::types::Types;

pub(crate) fn found(
    program: &Program,
    contracts: Option<&Contracts>,
    handlers: &Handlers<'_>,
    types: &Types,
) -> Vec<Diagnostic> {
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
    let mut found = Vec::new();
    file(
        (&program.statements, &program.starts),
        program.origin.as_ref(),
        &Around {
            classes: &classes,
            contracts,
            handlers,
            types,
        },
        &mut found,
    );
    found
}

/// What the whole program has.
struct Around<'a> {
    classes: &'a Classes,
    contracts: Option<&'a Contracts>,
    handlers: &'a Handlers<'a>,
    types: &'a Types,
}

fn file(
    (statements, starts): (&[Stmt], &[u32]),
    origin: Option<&Origin>,
    around: &Around<'_>,
    found: &mut Vec<Diagnostic>,
) {
    let types = around.types;
    let mut tested = BTreeSet::new();
    conditions(statements, &mut tested);
    let natives = statements.iter().filter_map(|statement| match statement {
        Stmt::ImportNative { alias, path, .. } => Some((alias.as_str(), path.as_str())),
        _ => None,
    });
    let look = Look {
        origin,
        classes: around.classes,
        contracts: around.contracts,
        handlers: around.handlers,
        natives: natives.collect(),
        tested,
        types,
        written: prove(statements, types, true, None),
        proven: prove(statements, types, false, None),
    };
    let top = At::default();
    look.body((statements, starts), &top, found);
    look.unasked((statements, starts), &top, found);
    let mut function = 0;
    for statement in statements {
        match statement {
            Stmt::HandlerDef {
                class_name,
                fields,
                body,
                ..
            } => {
                function += 1;
                let mut at = At {
                    function,
                    handler: Some(class_name),
                    ..At::default()
                };
                for field in fields {
                    at.copies.push(Held {
                        name: &field.name,
                        over: None,
                        depth: 0,
                    });
                    if let Some(label) = &field.annotation {
                        at.labels.push((&field.name, label));
                    }
                }
                look.body((body, &body.starts), &at, found);
                look.unasked((body, &body.starts), &at, found);
            }
            Stmt::Import { body, origin, .. } => {
                file((body, &body.starts), Some(origin), around, found)
            }
            _ => {}
        }
    }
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
                ..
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
/// the end: `Sent` and `Send`, or `Chapter` and `Chapters`, are two words.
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

/// One file being looked at.
struct Look<'a> {
    origin: Option<&'a Origin>,
    classes: &'a Classes,
    contracts: Option<&'a Contracts>,
    handlers: &'a Handlers<'a>,
    /// The native modules the file links, by alias.
    natives: HashMap<&'a str, &'a str>,
    /// The fields an `if` of the file reads: `p.y`. What is under it, or
    /// after it, may never run for want of one.
    tested: BTreeSet<String>,
    types: &'a Types,
    /// What is known from what the file writes out, and from labels too.
    written: Proof<'a>,
    proven: Proof<'a>,
}

/// A name that holds a copy: a loop's, of the element, or a handler's field,
/// of what was sent.
#[derive(Clone)]
struct Held<'a> {
    name: &'a str,
    over: Option<&'a LoopOver>,
    /// How many of `At::after` are inside where it is given.
    depth: usize,
}

/// Where in the file.
#[derive(Clone, Default)]
struct At<'a> {
    /// As `Proof` counts them.
    function: usize,
    handler: Option<&'a str>,
    /// The statement being looked at: from where it starts, to its end where
    /// that is known.
    place: Option<Span>,
    copies: Vec<Held<'a>>,
    /// The handler's fields that have a label.
    labels: Vec<(&'a str, &'a Label)>,
    /// The statements that may run after this one, from the outermost body in.
    after: Vec<&'a [Stmt]>,
    /// The names whose type the program asks about around here. What is done
    /// there to a name of another type is never reached.
    asked: Vec<&'a str>,
}

impl<'a> Look<'a> {
    fn body(
        &self,
        (statements, starts): (&'a [Stmt], &'a [u32]),
        around: &At<'a>,
        found: &mut Vec<Diagnostic>,
    ) {
        for (i, statement) in statements.iter().enumerate() {
            let mut at = around.clone();
            at.place = self.place(statement, starts.get(i).copied());
            at.after.push(&statements[i + 1..]);
            statement.each_expr(&mut |expr| asked_about(expr, &mut at.asked));
            statement.each_expr(&mut |expr| self.expr(expr, &at, found));
            self.left_out(statement, &at, found);
            match statement {
                Stmt::If { condition, body } => {
                    self.boolean(condition, "if requires a boolean", &at, found);
                    self.body((body, &body.starts), &at, found);
                }
                Stmt::Loop { over, body } => {
                    at.after.push(body);
                    if let Some(over) = over {
                        match self.kind(&over.iterable, &at) {
                            None | Some(ValueKind::Array | ValueKind::Object | ValueKind::Null) => {
                            }
                            Some(kind) => {
                                let message =
                                    format!("loop requires an array or object, found {}", a(kind));
                                found.push(self.impossible(message, None, &at));
                            }
                        }
                        // Each time round it is given again: what the body
                        // did before is not after.
                        at.copies.push(Held {
                            name: &over.value,
                            over: Some(over),
                            depth: at.after.len(),
                        });
                    }
                    self.body((body, &body.starts), &at, found);
                }
                Stmt::Assert(value) => self.boolean(value, "assert requires a boolean", &at, found),
                Stmt::Assign { name, value, .. } => self.change(name, value, &at, found),
                Stmt::Emit {
                    particle,
                    target,
                    result: Some(EmitResult::Fields(fields)),
                    ..
                } => {
                    let class = own_class(particle, target);
                    let answer = class.and_then(|class| Some((class, self.written.answer(class)?)));
                    if let Some((class, answer)) = answer {
                        for field in fields {
                            if let Some(there) = lacks(&answer, &field.field) {
                                let what = format!("what '{class}' answers");
                                let span = field.span;
                                found.push(self.missing(&what, &field.field, &there, span, &at));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Values that may be null, by their label, used with nobody asking: an
    /// error, as any other value is that its place does not take.
    fn unasked(&self, body: (&'a [Stmt], &'a [u32]), at: &At<'a>, found: &mut Vec<Diagnostic>) {
        let left = Vec::new();
        let look = self;
        let elements = Vec::new();
        unasked::Walk {
            look,
            found,
            left,
            elements,
        }
        .body(body, at, BTreeSet::new());
    }

    /// Where `statement`, which starts at `start`, is written.
    fn place(&self, statement: &Stmt, start: Option<u32>) -> Option<Span> {
        let span = match statement {
            Stmt::Assign { span, .. } | Stmt::Return { span, .. } | Stmt::Emit { span, .. } => {
                *span
            }
            _ => None,
        };
        span.or_else(|| Some(self.line(start?)))
    }

    /// The first line of a statement that keeps no place of its own.
    fn line(&self, start: u32) -> Span {
        let text = self.origin.map_or("", |origin| &origin.source);
        let line = text.chars().skip(start as usize).take_while(|c| *c != '\n');
        Span::new(start, start + line.count() as u32)
    }

    fn kind(&self, expr: &Expr, at: &At<'_>) -> Option<ValueKind> {
        let mut root = expr;
        while let Expr::Field(of, _) | Expr::Index(of, _) = root {
            root = of;
        }
        if matches!(root, Expr::Ident(name) if at.asked.contains(&name.as_str())) {
            return None;
        }
        let label = self.proven.type_of(expr, at.function)?;
        self.proven.kind_of(&label)
    }

    /// Null is never told of: what is null now may be the part that is not
    /// written yet.
    fn not(&self, expr: &Expr, wanted: ValueKind, at: &At<'_>) -> Option<ValueKind> {
        self.kind(expr, at)
            .filter(|kind| *kind != wanted && *kind != ValueKind::Null)
    }

    fn boolean(&self, expr: &Expr, asks: &str, at: &At<'_>, found: &mut Vec<Diagnostic>) {
        if let Some(kind) = self.not(expr, ValueKind::Boolean, at) {
            found.push(self.impossible(format!("{asks}, found {}", a(kind)), None, at));
        }
    }

    fn expr(&self, expr: &'a Expr, at: &At<'a>, found: &mut Vec<Diagnostic>) {
        match expr {
            Expr::Field(of, name) => self.read(of, name, at, found),
            Expr::Index(of, key) => {
                if let Expr::Str(name) = &**key {
                    self.read(of, name, at, found);
                }
            }
            Expr::Is(_, IsTest::Class(name)) => self.class(name, at, found),
            _ => {}
        }
        found.extend(self.answered(expr, at));
        if let Some((message, sign)) = self.fails(expr, at) {
            found.push(self.impossible(message, Some(sign), at));
        }
        expr.each_part(&mut |part| self.expr(part, at, found));
    }

    /// What `expr` says when it runs, if that is all it can do, and what it is
    /// written with. The words are the run's own (`interpreter.rs`,
    /// `runtime.c`).
    fn fails(&self, expr: &Expr, at: &At<'_>) -> Option<(String, Sign)> {
        use ValueKind::{Array, Boolean, Null, Number, Object, String as Text};
        match expr {
            Expr::Binary(left, op @ (BinOp::And | BinOp::Or), right) => {
                let wrong = self
                    .not(left, Boolean, at)
                    .or_else(|| self.not(right, Boolean, at))?;
                let message = format!("'{}' requires booleans, found {}", op.symbol(), a(wrong));
                Some((message, Sign::Op(*op)))
            }
            Expr::Binary(_, BinOp::Eq | BinOp::Ne, _) => None,
            Expr::Binary(left, op, right) => {
                let (l, r) = (self.kind(left, at)?, self.kind(right, at)?);
                let works = match (op, l, r) {
                    (_, Null, _) | (_, _, Null) => true,
                    (BinOp::Add, l, r) => joins(l, r),
                    _ => (l, r) == (Number, Number),
                };
                let message = format!(
                    "cannot apply '{}' to {} and {}{}",
                    op.symbol(),
                    a(l),
                    a(r),
                    crate::interpreter::instead(*op, l, r)
                );
                (!works).then_some((message, Sign::Op(*op)))
            }
            Expr::Unary(UnOp::Neg, of) => {
                let kind = self.not(of, Number, at)?;
                Some((format!("cannot negate {}", a(kind)), Sign::Op(BinOp::Sub)))
            }
            Expr::Unary(UnOp::Not, of) => {
                let kind = self.not(of, Boolean, at)?;
                Some((
                    format!("'not' requires a boolean, found {}", a(kind)),
                    Sign::Not,
                ))
            }
            Expr::Field(of, name) => {
                let kind = self.not(of, Object, at)?;
                let message = format!(
                    "cannot read field '{name}' of {} — '.' requires an object",
                    a(kind)
                );
                Some((message, Sign::Statement))
            }
            Expr::Index(of, _) => match self.kind(of, at)? {
                kind @ (Number | Boolean) => Some((
                    format!(
                        "cannot index {} — '[]' requires an array, an object or a string",
                        a(kind)
                    ),
                    Sign::Statement,
                )),
                _ => None,
            },
            Expr::Slice { value, .. } => match self.kind(value, at)? {
                Array | Text | Null => None,
                kind => Some((
                    format!(
                        "cannot take a range of {} — '[from, to]' requires an array or a string",
                        a(kind)
                    ),
                    Sign::Statement,
                )),
            },
            _ => None,
        }
    }

    fn impossible(&self, message: String, sign: Option<Sign>, at: &At<'_>) -> Diagnostic {
        let span = at.place.map(|place| {
            sign.and_then(|sign| self.sign(place, sign))
                .unwrap_or(place)
        });
        Diagnostic {
            severity: Severity::Error,
            ..self.doubt("impossible-operation", message, None, None, span, at)
        }
    }

    /// Where the operator is, when the statement has only one like it.
    fn sign(&self, place: Span, sign: Sign) -> Option<Span> {
        let is = |token: &Token| match sign {
            Sign::Op(BinOp::Add) => matches!(token, Token::Plus | Token::PlusEq),
            Sign::Op(BinOp::Sub) => matches!(token, Token::Minus),
            Sign::Op(BinOp::Mul) => matches!(token, Token::Star),
            Sign::Op(BinOp::Div) => matches!(token, Token::Slash),
            Sign::Op(BinOp::Lt) => matches!(token, Token::Lt),
            Sign::Op(BinOp::Gt) => matches!(token, Token::Gt),
            Sign::Op(BinOp::Le) => matches!(token, Token::Le),
            Sign::Op(BinOp::Ge) => matches!(token, Token::Ge),
            Sign::Op(BinOp::And) => matches!(token, Token::And),
            Sign::Op(BinOp::Or) => matches!(token, Token::Or),
            Sign::Not => matches!(token, Token::Not),
            _ => false,
        };
        let lexed = crate::lexer::tokenize(&self.origin?.source).ok()?;
        let first = lexed.starts.partition_point(|at| *at < place.start);
        let mut found = (first..lexed.tokens.len())
            .take_while(|&i| lexed.starts[i] < place.end)
            .filter(|&i| is(&lexed.tokens[i]));
        let one = found.next().filter(|_| found.next().is_none())?;
        Some(Span::new(lexed.starts[one], lexed.ends[one]))
    }

    /// A field read from a value written out in the file, or null, that never
    /// has it.
    fn read(&self, of: &Expr, name: &str, at: &At<'_>, found: &mut Vec<Diagnostic>) {
        let there = self
            .written
            .type_of(of, at.function)
            .and_then(|label| lacks(&label, name));
        if let Some(there) = there {
            let span = at
                .place
                .and_then(|place| read_span(self.origin, place, name));
            let what = format!("'{}'", spelled(of));
            found.push(self.missing(&what, name, &there, span, at));
        }
    }

    fn missing(
        &self,
        what: &str,
        name: &str,
        there: &[String],
        span: Option<Span>,
        at: &At<'_>,
    ) -> Diagnostic {
        let there = there.iter().map(String::as_str).filter(|n| *n != "_class");
        let near = closest_name(name, there);
        let hint = match &near {
            Some(near) => format!(" (try '{near}')"),
            None => String::new(),
        };
        let message = format!("{what} never has a field '{name}'{hint} — it reads as null");
        self.doubt("absent-field", message, Some(name), near, span, at)
    }

    /// A question about a field that the field's own label answers. A value
    /// it would catch does not reach the handler: whoever sent it is told, and
    /// what is written under the question never runs.
    fn answered(&self, expr: &Expr, at: &At<'_>) -> Option<Diagnostic> {
        let label = |of: &Expr| match of {
            Expr::Ident(name) => at.labels.iter().find(|(field, _)| field == name).copied(),
            _ => None,
        };
        let (name, message) = match expr {
            Expr::Binary(l, BinOp::Eq | BinOp::Ne, r) => {
                let of = match (&**l, &**r) {
                    (of, Expr::Null) | (Expr::Null, of) => of,
                    _ => return None,
                };
                let (name, label) = label(of)?;
                if self.types.admits_null(label) {
                    return None;
                }
                let label = in_a_sentence(&label.spelling());
                let message = format!(
                    "'{name}' ∈ {label} is never null here — write `∪ Null` in its label if it \
                     may be left out"
                );
                (name, message)
            }
            Expr::Is(of, IsTest::Kind(kind)) => {
                let (name, label) = label(of)?;
                if Entries::kinds(label, self.types)? != [*kind] {
                    return None;
                }
                let message = format!(
                    "'{name}' is always {} here, by its label — label it `Any` if the handler \
                     is to look for itself",
                    a(*kind)
                );
                (name, message)
            }
            _ => return None,
        };
        Some(self.doubt("answered-question", message, Some(name), None, at.place, at))
    }

    fn class(&self, name: &str, at: &At<'_>, found: &mut Vec<Diagnostic>) {
        if self.classes.had.contains(name) || self.classes.asked.contains(name) {
            return;
        }
        if let Some(near) = slip(name, self.classes.had.iter()) {
            let span = at
                .place
                .and_then(|place| asked_span(self.origin, place, name));
            let message = format!(
                "nothing here is a '{name}' (try '{near}') — `is` is false for a class nobody has"
            );
            let near = Some(near.clone());
            found.push(self.doubt("unknown-class", message, None, near, span, at));
        }
    }

    /// `name.part = …`, where `name` is a copy that is not read again.
    fn change(&self, name: &str, value: &Expr, at: &At<'_>, found: &mut Vec<Diagnostic>) {
        let Some(path) = own_part(name, value) else {
            return;
        };
        let Some(copy) = at.copies.iter().rev().find(|copy| copy.name == name) else {
            return;
        };
        if at.after[copy.depth..].iter().any(|body| reads(body, name)) {
            return;
        }
        let part = match path {
            [Expr::Str(part)] => format!(".{part}"),
            _ => "…".to_string(),
        };
        let instead = match copy.over {
            None => "the one who sent it keeps their own; return the changed value".to_string(),
            Some(over) if is_place(&over.iterable) => {
                let of = spelled(&over.iterable);
                match &over.key {
                    Some(key) => format!("write `{of}[{key}]{part} = …`"),
                    None => {
                        format!("write `loop i, {name} over {of}` and `{of}[i]{part} = …`")
                    }
                }
            }
            Some(_) => "keep the changed value where it is read".to_string(),
        };
        let message =
            format!("only the copy in '{name}' changes, and nothing reads it after — {instead}");
        found.push(self.doubt("unread-change", message, None, None, at.place, at));
    }

    /// A labelled field that what is sent, or given to a labelled name, never
    /// has, where it is not written out right there.
    fn left_out(&self, statement: &Stmt, at: &At<'_>, found: &mut Vec<Diagnostic>) {
        match statement {
            Stmt::Emit {
                particle, target, ..
            } => {
                self.sent(particle, target, at, found);
            }
            Stmt::Assign {
                name,
                value,
                annotation,
                ..
            } => {
                let Some(label) = self.written.label(name, at.function) else {
                    return;
                };
                let lacks = match (own_part(name, value), value) {
                    (Some(path), Expr::SetAt { value, .. }) => match self.written.part(label, path)
                    {
                        Some(label) => lacking(value, &label, &self.written, at.function),
                        None => return,
                    },
                    _ => lacking(value, label, &self.written, at.function),
                };
                for lack in self.untested(lacks, at) {
                    // The label itself, only where it is written in this
                    // statement: of another one the place is not known.
                    let here = annotation.as_ref().map(|_| Place::Here);
                    let place = lack.place.clone().or(here);
                    found.push(Diagnostic {
                        lacking: place.filter(|_| lack.how.is_null()).map(|place| Lacking {
                            place,
                            steps: lack.steps.clone(),
                        }),
                        ..self.misfit(&lack, Some(name), at)
                    });
                }
            }
            _ => {}
        }
    }

    /// Those that no `if` asks about first.
    fn untested(&self, lacks: Vec<Lack>, at: &At<'_>) -> Vec<Lack> {
        let known = |lack: &Lack| {
            let of = lack.of.split(['.', '[']).next().unwrap_or_default();
            self.tested.contains(&format!("{}{}", lack.of, lack.path))
                || lack.how == How::Wrong && at.asked.contains(&of)
        };
        lacks.into_iter().filter(|lack| !known(lack)).collect()
    }

    /// The error a part of a value that is not in its label is, in the words
    /// it has where the value is written at the label.
    fn misfit(&self, lack: &Lack, field: Option<&str>, at: &At<'_>) -> Diagnostic {
        let named = format!("field '{}{}'", lack.of, lack.path);
        let expected = lack.label.spelling();
        let (code, message) = lack.how.told(&named, &expected, &lack.actual);
        Diagnostic {
            severity: Severity::Error,
            expected: Some(expected),
            actual: (lack.how == How::Wrong).then(|| lack.actual.clone()),
            ..self.doubt(code, message, field, None, at.place, at)
        }
    }

    /// Whichever of the things `particle` can be is sent, its handler does
    /// not get what it asks for: said of the first.
    fn sent(&self, particle: &Expr, target: &EmitTarget, at: &At<'_>, found: &mut Vec<Diagnostic>) {
        let Some(given) = self.written.type_of(particle, at.function) else {
            return;
        };
        let mut first: Option<(&str, Vec<Lack>)> = None;
        for member in members(&given) {
            let Some((class, label)) =
                class_of(member).and_then(|class| Some((class, self.takes(class, target)?)))
            else {
                return;
            };
            // What is written out says more than its type does.
            let written = match particle {
                Expr::Object(_) => true,
                Expr::Ident(name) => self.written.only(name, at.function).is_some(),
                _ => false,
            };
            let lacks = match written {
                true => lacking(particle, &label, &self.written, at.function),
                false => member_lacks(particle, member, &label, self.types),
            };
            if lacks.is_empty() {
                return;
            }
            first.get_or_insert((class, lacks));
        }
        let Some((class, lacks)) = first else {
            return;
        };
        let module = match target {
            EmitTarget::Module(alias) => {
                let contract = self.contract(alias);
                Some((alias.as_str(), contract.map_or(alias.as_str(), |c| &c.name)))
            }
            _ => None,
        };
        let alias = module.map_or("this", |(alias, _)| alias);
        let taker = crate::entry::taker(module.map(|(_, name)| name), class);
        for lack in self.untested(lacks, at) {
            // The field itself, and not something in it.
            let whole = !matches!(particle, Expr::Object(_)) && lack.path[1..] == lack.field;
            if whole && lack.how == How::Unnamed {
                let label = self.takes(class, target);
                let names = match &label {
                    Some(Label::Fields(asked)) => asked.iter().map(|(name, _)| &**name).collect(),
                    _ => Vec::new(),
                };
                found.push(Diagnostic {
                    handler: at.handler.map(str::to_owned),
                    ..unnamed_by(module, class, &lack.field, names, at.place, self.origin)
                });
                continue;
            }
            let mut told = self.misfit(&lack, Some(&lack.field), at);
            if whole && lack.how == How::Missing {
                let expected = lack.label.spelling();
                let shown = in_a_sentence(&expected);
                let label = match expected.chars().count() {
                    0..=60 => format!("label it `{expected} ∪ Null`"),
                    _ => "add `∪ Null` to its label".to_string(),
                };
                told.message = format!(
                    "{taker} takes '{}' ∈ {shown}, and '{}' does not give it — give it, or {label} \
                     there if it may be left out",
                    lack.field, lack.of
                );
            }
            if alias == "this" {
                if let Some((fields, origin, _)) = self.handlers.get(class) {
                    let field = fields.iter().find(|field| field.field == lack.field);
                    told.declared_at = field.and_then(|field| field.span.zip(origin.cloned()));
                }
                let missing = lack.how.is_null();
                told.lacking = missing.then(|| match lack.place {
                    Some(place) => Lacking {
                        place,
                        steps: lack.steps,
                    },
                    None => Lacking {
                        place: Place::Field(class.to_string(), lack.field.clone()),
                        steps: lack.steps[1..].to_vec(),
                    },
                });
            } else {
                // The module's label is not the program's to widen.
                let said = told.message.split(" — ").next().unwrap_or_default();
                told.message = match whole && lack.how == How::Missing {
                    true => said.to_string(),
                    false => format!("{taker}: {said}"),
                };
            }
            told.particle = Some(class.to_string());
            told.target = Some(alias.to_string());
            found.push(told);
        }
    }

    fn contract(&self, alias: &str) -> Option<&ModuleContract> {
        self.contracts?.get(*self.natives.get(alias)?)
    }

    /// The type of what the handler for `class` at `target` takes. A field
    /// with no label may hold anything.
    fn takes(&self, class: &str, target: &EmitTarget) -> Option<Label> {
        let any = || Label::Named("Any".to_string());
        let (fields, open) = match target {
            EmitTarget::This => {
                let (fields, _, open) = self.handlers.get(class)?;
                let each = fields.iter().map(|field| {
                    let label = field.annotation.clone().unwrap_or_else(any);
                    (field.field.clone(), label)
                });
                (each.collect(), *open)
            }
            EmitTarget::Module(alias) => {
                let handlers = self.contract(alias)?.handlers.as_ref()?;
                let handler = handlers.iter().find(|handler| handler.name == class)?;
                let each = handler.fields.iter().map(|field| {
                    let label = field.type_name.as_deref();
                    let label = label.and_then(|label| crate::parser::parse_label(label).ok());
                    (field.wire_name.clone(), label.unwrap_or_else(any))
                });
                (each.collect(), handler.other_fields)
            }
            _ => return None,
        };
        Some(match open {
            true => Label::Open(fields),
            false => Label::Fields(fields),
        })
    }

    fn doubt(
        &self,
        code: &'static str,
        message: String,
        field: Option<&str>,
        suggestion: Option<String>,
        span: Option<Span>,
        at: &At<'_>,
    ) -> Diagnostic {
        Diagnostic {
            code,
            severity: Severity::Warning,
            message,
            handler: at.handler.map(str::to_owned),
            particle: None,
            target: None,
            field: field.map(str::to_owned),
            expected: None,
            actual: None,
            suggestion,
            span,
            origin: self.origin.cloned(),
            declared_at: None,
            lacking: None,
        }
    }
}

/// What an operation is written with, to find it in the text.
#[derive(Clone, Copy)]
enum Sign {
    Op(BinOp),
    Not,
    /// The statement will do.
    Statement,
}

/// "a number", as the run names what it was given.
fn a(kind: ValueKind) -> String {
    let name = kind.name().to_lowercase();
    let article = match name.chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    };
    format!("{article} {name}")
}

/// Every part of a value that the `if`s in `body` read, as it is written.
fn conditions(body: &[Stmt], parts: &mut BTreeSet<String>) {
    fn read(expr: &Expr, parts: &mut BTreeSet<String>) {
        if let Expr::Field(..) | Expr::Index(..) = expr {
            parts.insert(spelled(expr));
        }
        expr.each_part(&mut |part| read(part, parts));
    }
    for statement in body {
        match statement {
            Stmt::If { condition, body } => {
                read(condition, parts);
                conditions(body, parts);
            }
            Stmt::Loop { body, .. } | Stmt::HandlerDef { body, .. } => conditions(body, parts),
            _ => {}
        }
    }
}

/// The names `expr` asks the type or class of.
fn asked_about<'a>(expr: &'a Expr, names: &mut Vec<&'a str>) {
    if let Expr::Is(of, _) = expr {
        let mut root = &**of;
        while let Expr::Field(inner, _) | Expr::Index(inner, _) = root {
            root = inner;
        }
        if let Expr::Ident(name) = root {
            names.push(name);
        }
    }
    expr.each_part(&mut |part| asked_about(part, names));
}

/// The fields `label` names, when it is only objects written out in the
/// program, or null, and none of them has `name`.
fn lacks(label: &Label, name: &str) -> Option<Vec<String>> {
    let members = match label {
        Label::Union(members) => members.as_slice(),
        one => std::slice::from_ref(one),
    };
    let mut there = Vec::new();
    for member in members {
        match member {
            Label::Fields(fields) if fields.iter().all(|(field, _)| field != name) => {
                there.extend(fields.iter().map(|(field, _)| field.clone()))
            }
            Label::Named(null) if null == ValueKind::Null.name() => {}
            _ => return None,
        }
    }
    (name != "_class" && members.iter().any(|m| matches!(m, Label::Fields(_)))).then_some(there)
}

/// The path of `name.path = …`, given the value such a statement assigns.
fn own_part<'e>(name: &str, value: &'e Expr) -> Option<&'e [Expr]> {
    match value {
        Expr::SetAt { base, path, .. } if matches!(&**base, Expr::Ident(of) if of == name) => {
            Some(path)
        }
        _ => None,
    }
}

/// Whether anything in `body` reads `name`, but for a change to a part of it,
/// which reads it for nobody else.
fn reads(body: &[Stmt], name: &str) -> bool {
    fn within(expr: &Expr, name: &str) -> bool {
        let mut found = matches!(expr, Expr::Ident(read) if read == name);
        expr.each_part(&mut |part| found = found || within(part, name));
        found
    }
    body.iter().any(|statement| {
        let mut found = false;
        match statement {
            Stmt::Assign {
                name: to, value, ..
            } if to == name && own_part(name, value).is_some() => {}
            _ => statement.each_expr(&mut |expr| found = found || within(expr, name)),
        }
        found
            || match statement {
                Stmt::If { body, .. } | Stmt::Loop { body, .. } => reads(body, name),
                Stmt::Emit {
                    target: EmitTarget::Module(alias),
                    ..
                } => alias == name,
                _ => false,
            }
    })
}

/// Whether a part of `expr` can be written: a name, or a part of one.
fn is_place(expr: &Expr) -> bool {
    match expr {
        Expr::Ident(_) => true,
        Expr::Field(of, _) => is_place(of),
        Expr::Index(of, key) => {
            is_place(of) && matches!(&**key, Expr::Ident(_) | Expr::Number(_) | Expr::Str(_))
        }
        _ => false,
    }
}

/// Where the class `name` is asked for, in the statement at `place`: after
/// `is`, or `is not`.
fn asked_span(origin: Option<&Origin>, place: Span, name: &str) -> Option<Span> {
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
            ("Chapter", "Chapters"),
            ("ChatMessage", "Message"),
            ("RowMoved", "RowSaved"),
            ("Ok", "On"),
        ] {
            assert!(!is_slip(one, other) && !is_slip(other, one), "{one}");
        }
    }
}
