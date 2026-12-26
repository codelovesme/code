// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! A value whose own label says it may be null, used where null cannot be,
//! with nothing before it that asked: `n ∈ Number ∪ Null` and then `n + 1`.
//! The label says both, so the program answers for both (#216).
//!
//! What has been asked is followed down each body as it runs: `if n = null,
//! return` answers for all that comes after, `if n ≠ null` for what is under
//! it, `n ≠ null and n > 3` for its own right side, and `n = 0` puts a value
//! where null could have been. Only a name with a label written on it, and
//! the parts that label gives one, are followed: `xs[i]` past the end and a
//! value with no label are null too, and are nobody's promise.

use std::collections::BTreeSet;

use super::{At, Look, Sign};
use crate::ast::{
    in_a_sentence, BinOp, EmitResult, EmitTarget, Expr, FieldKey, IsTest, Label, Span, Stmt, UnOp,
    ValueKind,
};
use crate::diagnostics::{spelled, Diagnostic, Severity};
use crate::entry::own_class;

/// The places known to hold a value, as they are written: `n`, `p.name`.
type Asked = BTreeSet<String>;

/// How far down a value handed on whole is looked at. Types that hold each
/// other go down for ever.
const DEEPEST: usize = 4;

/// The end of a body: what is known there, or nothing runs after it.
type After = Option<Asked>;

pub(super) struct Walk<'w, 'a> {
    pub(super) look: &'w Look<'a>,
    pub(super) found: &'w mut Vec<Diagnostic>,
    /// What is known where each loop around is left with a `break`.
    pub(super) left: Vec<Vec<Asked>>,
    /// The names the loops around give one element of a labelled list at a
    /// time, each with the label that list has for it.
    pub(super) elements: Vec<(&'a str, Option<Label>)>,
}

impl<'a> Walk<'_, 'a> {
    pub(super) fn body(
        &mut self,
        (statements, starts): (&'a [Stmt], &'a [u32]),
        around: &At<'a>,
        mut asked: Asked,
    ) -> After {
        for (i, statement) in statements.iter().enumerate() {
            let mut at = around.clone();
            at.place = self.look.place(statement, starts.get(i).copied());
            asked = self.statement(statement, &at, asked)?;
        }
        Some(asked)
    }

    fn statement(&mut self, statement: &'a Stmt, at: &At<'a>, mut asked: Asked) -> After {
        match statement {
            Stmt::Assign {
                name,
                value,
                annotation,
                ..
            } => {
                self.uses(value, at, &mut asked);
                let label = self.look.written.label(name, at.function);
                match value {
                    Expr::SetAt {
                        base, path, value, ..
                    } if matches!(&**base, Expr::Ident(of) if of == name) => {
                        let part = path.iter().fold(Expr::Ident(name.clone()), |of, key| {
                            Expr::Index(Box::new(of), Box::new(key.clone()))
                        });
                        let label = label.and_then(|l| self.look.written.part(l, path));
                        if let Some(label) = label {
                            self.given(value, &label, &spelled(&part), at, &mut asked);
                        }
                        let holds = self.holds(value, at, &asked).unwrap_or(true);
                        if let Some(part) = place(&part) {
                            forget(&mut asked, &part);
                            holds.then(|| asked.insert(part));
                        }
                    }
                    _ => {
                        if let Some(label) = label {
                            self.given(value, label, name, at, &mut asked);
                        }
                        // `if n = null, n = r.first`: given on purpose, what
                        // is not known to be null is taken to be a value. Not
                        // where the label is, which says it may be null.
                        let holds = self.holds(value, at, &asked);
                        let holds = holds.unwrap_or(annotation.is_none());
                        forget(&mut asked, name);
                        holds.then(|| asked.insert(name.clone()));
                    }
                }
            }
            Stmt::If { condition, body } => {
                self.boolean(condition, "if", at, &mut asked);
                let (yes, no) = self.answers(condition, at);
                let under = joined(&asked, yes);
                let after = joined(&asked, no);
                let under = self.body((body, &body.starts), at, under);
                return Some(match under {
                    Some(under) => &under & &after,
                    None => after,
                });
            }
            Stmt::Assert(condition) => {
                self.boolean(condition, "assert", at, &mut asked);
                asked = joined(&asked, self.answers(condition, at).0);
            }
            Stmt::Loop { over, body } => {
                if let Some(over) = over {
                    self.uses(&over.iterable, at, &mut asked);
                    let needs = "`loop … over` needs a list or an object";
                    self.used(&over.iterable, needs, Sign::Statement, at, &mut asked);
                }
                // The second time round, what the first one did has been done.
                changed(body, &mut asked);
                if let Some(over) = over {
                    forget(&mut asked, &over.value);
                    over.key.iter().for_each(|key| forget(&mut asked, key));
                }
                if let Some(over) = over {
                    let element = self
                        .label(&over.iterable, at)
                        .and_then(|of| self.element(&of));
                    self.elements.push((&over.value, element));
                }
                self.left.push(Vec::new());
                self.body((body, &body.starts), at, asked.clone());
                if over.is_some() {
                    self.elements.pop();
                }
                let mut ways = self.left.pop().unwrap_or_default();
                if over.is_some() {
                    ways.push(asked);
                }
                return ways.into_iter().reduce(|a, b| &a & &b);
            }
            Stmt::Break => {
                if let Some(ways) = self.left.last_mut() {
                    ways.push(asked);
                }
                return None;
            }
            Stmt::Continue => return None,
            Stmt::Return { value, .. } => {
                self.uses(value, at, &mut asked);
                return None;
            }
            Stmt::Emit {
                particle,
                target,
                result,
                ..
            } => {
                self.uses(particle, at, &mut asked);
                let class = own_class(particle, target);
                let takes = class.and_then(|class| self.look.takes(class, target));
                if let (Some(takes), Expr::Object(_)) = (takes, particle) {
                    let named = match target {
                        EmitTarget::Module(alias) => format!("{alias}: "),
                        _ => String::new(),
                    };
                    let named = format!("{named}{}", class.unwrap_or_default());
                    self.given(particle, &takes, &named, at, &mut asked);
                }
                match result {
                    Some(EmitResult::Whole(name)) => forget(&mut asked, name),
                    Some(EmitResult::Fields(fields)) => {
                        let names = fields.iter().map(|field| &field.name);
                        names.for_each(|name| forget(&mut asked, name));
                    }
                    None | Some(EmitResult::Unwanted) => {}
                }
            }
            Stmt::LinkRuntime { path: value, .. } | Stmt::Unlink(value) => {
                self.uses(value, at, &mut asked)
            }
            _ => {}
        }
        Some(asked)
    }

    /// `condition` as what an `if` stands on.
    fn boolean(&mut self, condition: &Expr, says: &str, at: &At<'_>, asked: &mut Asked) {
        self.uses(condition, at, asked);
        let needs = format!("`{says}` needs a boolean");
        self.used(condition, &needs, Sign::Statement, at, asked);
    }

    /// Every place in `expr` where null cannot be, in the order it runs.
    fn uses(&mut self, expr: &Expr, at: &At<'_>, asked: &mut Asked) {
        match expr {
            Expr::Binary(left, op @ (BinOp::And | BinOp::Or), right) => {
                let needs = format!("'{}' needs booleans", op.symbol());
                self.uses(left, at, asked);
                self.used(left, &needs, Sign::Op(*op), at, asked);
                // The right side runs only for one answer of the left.
                let (yes, no) = self.answers(left, at);
                let mut there = joined(asked, if *op == BinOp::And { yes } else { no });
                self.uses(right, at, &mut there);
                self.used(right, &needs, Sign::Op(*op), at, &mut there);
            }
            Expr::Binary(left, op, right) => {
                self.uses(left, at, asked);
                self.uses(right, at, asked);
                let needs = match op {
                    BinOp::Eq | BinOp::Ne => return,
                    _ => format!("'{}' takes no null", op.symbol()),
                };
                for (one, other) in [(left, right), (right, left)] {
                    // A list takes null as one more element.
                    if *op != BinOp::Add || !self.may_be_a_list(other, at) {
                        self.used(one, &needs, Sign::Op(*op), at, asked);
                    }
                }
            }
            Expr::Unary(op, of) => {
                self.uses(of, at, asked);
                let (needs, sign) = match op {
                    UnOp::Neg => ("'-' takes no null", Sign::Op(BinOp::Sub)),
                    UnOp::Not => ("'not' needs a boolean", Sign::Not),
                };
                self.used(of, needs, sign, at, asked);
            }
            Expr::Field(of, name) => {
                self.uses(of, at, asked);
                let needs = format!("`.{name}` needs an object");
                self.used(of, &needs, Sign::Statement, at, asked);
            }
            Expr::Index(of, key) => {
                self.uses(of, at, asked);
                self.used(of, "null has no elements", Sign::Statement, at, asked);
                self.uses(key, at, asked);
                self.used(key, "null is no index", Sign::Statement, at, asked);
            }
            Expr::LengthOf(of) => {
                self.uses(of, at, asked);
                self.used(of, "null has no length", Sign::Statement, at, asked);
            }
            Expr::Slice { value, from, to } => {
                self.uses(value, at, asked);
                self.used(value, "null has no range", Sign::Statement, at, asked);
                for bound in [from, to] {
                    self.uses(bound, at, asked);
                    let needs = "a range goes from a number to a number";
                    self.used(bound, needs, Sign::Statement, at, asked);
                }
            }
            _ => expr.each_part(&mut |part| self.uses(part, at, asked)),
        }
    }

    /// What of `value` a place labelled `label` does not take because it may
    /// be null.
    fn given(&mut self, value: &Expr, label: &Label, to: &str, at: &At<'_>, asked: &mut Asked) {
        let label = self.look.types.resolve(label);
        match (value, label) {
            (Expr::Object(literal), Label::Fields(fields) | Label::Open(fields)) => {
                for (key, value) in literal {
                    let FieldKey::Literal(key) = key else {
                        continue;
                    };
                    if let Some((_, label)) = fields.iter().find(|(field, _)| field == key) {
                        self.given(value, label, &format!("{to}.{key}"), at, asked);
                    }
                }
            }
            (Expr::Array(items), Label::ArrayOf(element)) => {
                for item in items {
                    self.given(item, element, &format!("{to}[…]"), at, asked);
                }
            }
            // `m += [n]`: what joins a list is held to it too.
            (Expr::Binary(left, BinOp::Add, right), Label::ArrayOf(_)) => {
                self.given(left, label, to, at, asked);
                self.given(right, label, to, at, asked);
            }
            _ => {
                if !self.look.types.admits_null(label) {
                    let expects = in_a_sentence(&label.spelling());
                    let needs = format!("'{to}' expects {expects}");
                    self.used(value, &needs, Sign::Statement, at, asked);
                }
                self.parts(value, label, to, at, asked);
            }
        }
    }

    /// The same for a value handed on whole: each part that its own label
    /// says may be null, where the part it is given to may not.
    fn parts(&mut self, value: &Expr, label: &Label, to: &str, at: &At<'_>, asked: &mut Asked) {
        let Some(own) = place(value).and_then(|_| self.label(value, at)) else {
            return;
        };
        let (Some(own), Some(label)) = (self.value(&own), self.value(label)) else {
            return;
        };
        // A type is never wider than itself, and one that holds itself has
        // no end to look for.
        if own == label || to.matches('.').count() > DEEPEST {
            return;
        }
        match (&own, &label) {
            (
                Label::Fields(own) | Label::Open(own),
                Label::Fields(fields) | Label::Open(fields),
            ) => {
                for (key, label) in fields {
                    if own.iter().any(|(field, _)| field == key) {
                        let part = Expr::Field(Box::new(value.clone()), key.clone());
                        self.given(&part, label, &format!("{to}.{key}"), at, asked);
                    }
                }
            }
            (Label::ArrayOf(own), Label::ArrayOf(element)) => {
                let types = self.look.types;
                let null = self
                    .kinds(own)
                    .is_some_and(|own| own.contains(&ValueKind::Null));
                if null && !types.admits_null(element) {
                    let name = spelled(value);
                    let message = format!(
                        "'{name}' may have null in it, and '{to}' expects {} — take what \
                         is not null into a list of its own first",
                        in_a_sentence(&label.spelling())
                    );
                    self.tell(message, &name, at.place, at);
                }
            }
            _ => {}
        }
    }

    /// Tells of `expr`, used where null cannot be, when its label says it may
    /// be null and nothing has asked. Told once: past it, it was no null.
    fn used(&mut self, expr: &Expr, needs: &str, sign: Sign, at: &At<'_>, asked: &mut Asked) {
        let Some((name, label)) = self.open(expr, at) else {
            return;
        };
        if !asked.insert(name.clone()) {
            return;
        }
        let label = in_a_sentence(&label.spelling());
        let message = format!(
            "'{name}' ∈ {label} may be null here, and {needs} — ask first: \
             `if {name} = null, …`, or `assert {name} ≠ null` where it never is"
        );
        let span = at.place.map(|place| {
            let sign = match sign {
                Sign::Statement => None,
                sign => self.look.sign(place, sign),
            };
            sign.unwrap_or(place)
        });
        self.tell(message, &name, span, at);
    }

    fn tell(&mut self, message: String, name: &str, span: Option<Span>, at: &At<'_>) {
        self.found.push(Diagnostic {
            severity: Severity::Error,
            ..self
                .look
                .doubt("unasked-null", message, Some(name), None, span, at)
        });
    }

    /// The place `expr` is, and its label, where that is a type and null.
    fn open(&self, expr: &Expr, at: &At<'_>) -> Option<(String, Label)> {
        let name = place(expr)?;
        let label = self.label(expr, at)?;
        let kinds = self.kinds(&label)?;
        (kinds.contains(&ValueKind::Null) && kinds.len() > 1).then_some((name, label))
    }

    /// The kinds a value in `label` may be of. `None` when it may be any.
    fn kinds(&self, label: &Label) -> Option<Vec<ValueKind>> {
        match self.look.types.resolve(label) {
            Label::Union(members) => {
                let each = members.iter().map(|member| self.kinds(member));
                Some(each.collect::<Option<Vec<_>>>()?.concat())
            }
            one => Some(vec![self.look.types.kind_of(one)?]),
        }
    }

    /// The label written for `expr`: on the name, or in that label for a part.
    fn label(&self, expr: &Expr, at: &At<'_>) -> Option<Label> {
        match expr {
            Expr::Ident(name) => {
                let mut around = self.elements.iter().rev();
                match around.find(|(element, _)| element == name) {
                    Some((_, label)) => label.clone(),
                    None => self.look.written.label(name, at.function).cloned(),
                }
            }
            Expr::Field(of, name) => match self.value(&self.label(of, at)?)? {
                Label::Fields(fields) | Label::Open(fields) => {
                    Some(fields.into_iter().find(|(field, _)| field == name)?.1)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// What `label` says of a value that is not null.
    fn value(&self, label: &Label) -> Option<Label> {
        let types = self.look.types;
        let (value, _) = types.resolve(label).clone().without_null();
        value.map(|value| types.resolve(&value).clone())
    }

    /// The label a list in `label` has for each of its elements.
    fn element(&self, label: &Label) -> Option<Label> {
        match self.value(label)? {
            Label::ArrayOf(element) => Some(*element),
            _ => None,
        }
    }

    /// Whether `expr` may be a list, as far as anyone knows.
    fn may_be_a_list(&self, expr: &Expr, at: &At<'_>) -> bool {
        let label = self.label(expr, at);
        let label = label.or_else(|| self.look.proven.type_of(expr, at.function));
        let kinds = label.and_then(|label| self.kinds(&label));
        kinds.is_none_or(|kinds| kinds.contains(&ValueKind::Array))
    }

    /// Whether `value` is no null. `None` when nobody says.
    fn holds(&self, value: &Expr, at: &At<'_>, asked: &Asked) -> Option<bool> {
        if place(value).is_some_and(|name| asked.contains(&name)) {
            return Some(true);
        }
        match value {
            Expr::Null => Some(false),
            Expr::Ident(_) | Expr::Field(..) | Expr::Index(..) => {
                let label = self.label(value, at);
                let label = label.or_else(|| self.look.proven.type_of(value, at.function))?;
                (label != Label::Named("Any".to_string()))
                    .then(|| !self.look.types.admits_null(&label))
            }
            Expr::Labelled(of, _) => self.holds(of, at, asked),
            // An operation answers with a value or not at all.
            _ => Some(true),
        }
    }

    /// What is known when `condition` is true, and when it is false.
    fn answers(&self, condition: &Expr, at: &At<'_>) -> (Asked, Asked) {
        let known = |expr: &Expr| place(expr).into_iter().collect::<Asked>();
        let nothing = Asked::new;
        match condition {
            Expr::Binary(left, op @ (BinOp::Eq | BinOp::Ne), right) => {
                let (same, other) = match (&**left, &**right) {
                    (Expr::Null, of) | (of, Expr::Null) => (nothing(), known(of)),
                    // The same as something that is no null.
                    (l, r) if self.holds(r, at, &nothing()) == Some(true) => (known(l), nothing()),
                    (l, r) if self.holds(l, at, &nothing()) == Some(true) => (known(r), nothing()),
                    _ => (nothing(), nothing()),
                };
                match op {
                    BinOp::Eq => (same, other),
                    _ => (other, same),
                }
            }
            Expr::Binary(left, BinOp::And, right) => {
                let (l, r) = (self.answers(left, at), self.answers(right, at));
                (joined(&l.0, r.0), &l.1 & &r.1)
            }
            Expr::Binary(left, BinOp::Or, right) => {
                let (l, r) = (self.answers(left, at), self.answers(right, at));
                (&l.0 & &r.0, joined(&l.1, r.1))
            }
            Expr::Unary(UnOp::Not, of) => {
                let (yes, no) = self.answers(of, at);
                (no, yes)
            }
            Expr::Is(of, test) => {
                let null = match test {
                    IsTest::Kind(kind) => *kind == ValueKind::Null,
                    IsTest::Class(_) => false,
                    IsTest::Label(label) => self.look.types.admits_null(label),
                };
                match null {
                    true => (nothing(), known(of)),
                    false => (known(of), nothing()),
                }
            }
            _ => (nothing(), nothing()),
        }
    }
}

/// `n`, `p.name`: what is asked about by the words it is written with.
fn place(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(name) => Some(name.clone()),
        Expr::Field(of, name) => Some(format!("{}.{name}", place(of)?)),
        Expr::Index(of, key) => match &**key {
            Expr::Str(name) => Some(format!("{}.{name}", place(of)?)),
            _ => None,
        },
        _ => None,
    }
}

/// `name` is given anew: nothing is known of it, or of its parts.
fn forget(asked: &mut Asked, name: &str) {
    let of = |known: &String| {
        known
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('.'))
    };
    asked.retain(|known| known != name && !of(known));
}

fn joined(asked: &Asked, mut more: Asked) -> Asked {
    more.extend(asked.iter().cloned());
    more
}

/// Forgets each name that `body` gives anew.
fn changed(body: &[Stmt], asked: &mut Asked) {
    for statement in body {
        match statement {
            Stmt::Assign { name, .. } => forget(asked, name),
            Stmt::Emit {
                result: Some(EmitResult::Whole(name)),
                ..
            } => forget(asked, name),
            Stmt::Emit {
                result: Some(EmitResult::Fields(fields)),
                ..
            } => fields.iter().for_each(|field| forget(asked, &field.name)),
            Stmt::If { body, .. } | Stmt::Loop { body, .. } => changed(body, asked),
            _ => {}
        }
    }
}
