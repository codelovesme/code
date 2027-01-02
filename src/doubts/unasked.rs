// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What each value can be at each place, followed down a body as it runs, and
//! what is told by it.
//!
//! A value whose own label says it may be null, used where null cannot be,
//! with nothing before it that asked: `n ∈ Number ∪ Null` and then `n + 1`.
//! The label says both, so the program answers for both. What a
//! handler answers has such a type too, with nobody writing it: a field that
//! only some of its answers have may be null. `xs[i]` past the end and other
//! values with no label are null too, and are nobody's promise.
//!
//! A question that is never true, `r ∈ Quotiant` or `r ∈ Quotient` after
//! `if r ∈ Quotient, return`, and a field that is never there. What stands
//! under such a question never runs, and such a field is always null, so
//! neither can be what was meant.
//!
//! What has been asked holds for what comes after: `if n = null, return`
//! answers for all of it, `if n ≠ null` for what is under it, `n ≠ null and
//! n > 3` for its own right side, and `n = 0` puts a value where null could
//! have been. `r ∈ Quotient` leaves of a type what is one.

use std::collections::{BTreeMap, BTreeSet};

use super::{At, Look, Sign};
use crate::ast::{
    in_a_sentence, BinOp, EmitResult, EmitTarget, Expr, FieldKey, IsTest, Label, LabelValue, Span,
    Stmt, UnOp, ValueKind,
};
use crate::diagnostics::{closest_name, spelled, Diagnostic, Severity};
use crate::entry::{any, class_sent, place, unmeant, UNSURE};
use crate::held::address;
use crate::lacks::class_of;

/// What is known at one place of a body, by the places in it as they are
/// written: `n`, `p.name`.
#[derive(Clone, Default)]
pub(super) struct Asked {
    /// Those that hold a value.
    held: BTreeSet<String>,
    /// What a place can be here, where that is not all it can be anywhere.
    types: BTreeMap<String, Label>,
    /// What a place was last given, where the label written on it says no
    /// more than that it may be that. Not what a question is held against:
    /// `odd ∈ Any = 5` may be asked whether it is a text.
    given: BTreeMap<String, Label>,
    /// The names given a value whose type is somebody's promise, though it is
    /// written on no label: what a handler answers, or a part of it.
    promised: BTreeSet<String>,
    /// The names of answers that are no failure: nobody asked under the emit,
    /// so one went up from there.
    went_up: BTreeSet<String>,
    /// Those told of already as what may be something else: once is enough.
    told: BTreeSet<String>,
}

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
    /// Whether the place a value is given to looks at it as the program runs,
    /// a name with a label, so that an `Any` is asked about by that.
    pub(super) looks: bool,
    /// The names the loops around give one element of a list at a time, each
    /// with the file's own name that list is read from.
    pub(super) lists: Vec<(&'a str, Option<String>)>,
}

/// What of a value a place does not take.
enum Misfit {
    /// The part at this path may be anything.
    Any(String),
    /// The part at this path may be one of these too.
    Of(String, Label),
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

    /// Keeps what `value` is here, where what was asked before says more than
    /// it is anywhere.
    fn known(&self, value: &Expr, at: &At<'_>, asked: &Asked) {
        if asked.types.is_empty() {
            return;
        }
        if let Expr::Binary(left, BinOp::Add, right) = value {
            self.known(left, at, asked);
            self.known(right, at, asked);
        }
        let ever = self.look.proven.type_of(value, at.function);
        if let Some(here) = self
            .typed(value, at, asked)
            .filter(|here| Some(here) != ever.as_ref())
        {
            self.look.known.borrow_mut().insert(address(value), here);
        }
    }

    /// What is known where a handler's `Exception … =>` begins, of the names
    /// its body gives a value: that they may not have come to one.
    pub(super) fn unfilled<'n>(&self, names: impl Iterator<Item = &'n str>, at: &At<'_>) -> Asked {
        let mut asked = Asked::default();
        for name in names {
            let label = self.look.written.label(name, at.function).cloned();
            let known = label.or_else(|| {
                let name = Expr::Ident(name.to_string());
                self.look.proven.type_of(&name, at.function)
            });
            if let Some(known) = known {
                let null = Label::Named(ValueKind::Null.name().to_string());
                asked
                    .types
                    .insert(name.to_string(), Label::Union(vec![known, null]));
                asked.promised.insert(name.to_string());
            }
        }
        asked
    }

    fn statement(&mut self, statement: &'a Stmt, at: &At<'a>, mut asked: Asked) -> After {
        match statement {
            Stmt::Assign {
                name,
                value,
                annotation,
                ..
            } => {
                self.known(value, at, &asked);
                self.uses(value, at, &mut asked);
                let label = self.look.labels.get(&address(value)).copied();
                match value {
                    Expr::SetAt {
                        base, path, value, ..
                    } if matches!(&**base, Expr::Ident(of) if of == name) => {
                        let part = path.iter().fold(Expr::Ident(name.clone()), |of, key| {
                            Expr::Index(Box::new(of), Box::new(key.clone()))
                        });
                        let label = label.and_then(|l| self.look.written.part(l, path));
                        self.looks = true;
                        if let Some(label) = label {
                            self.given(value, &label, &spelled(&part), at, &mut asked);
                        }
                        self.looks = false;
                        let holds = self.holds(value, at, &asked).unwrap_or(true);
                        // It may have one more field now.
                        asked.types.remove(name);
                        if let Some(part) = place(&part) {
                            asked.forget(&part);
                            holds.then(|| asked.held.insert(part));
                        }
                    }
                    _ => {
                        self.looks = true;
                        if let Some(label) = label {
                            self.given(value, label, name, at, &mut asked);
                        }
                        self.looks = false;
                        // `if n = null, n = r.first`: given on purpose, what
                        // is not known to be null is taken to be a value. Not
                        // where the label is, which says it may be null.
                        let holds = self.holds(value, at, &asked);
                        let holds = holds.unwrap_or(annotation.is_none());
                        // A label on it says what it is.
                        let promise = self
                            .promise(value, &asked)
                            .filter(|()| label.is_none())
                            .and_then(|()| self.typed(value, at, &asked));
                        let now = self.here(value, at, &asked);
                        // Of what the label narrows, the label says more.
                        let given = now.clone().filter(|now| {
                            let within = |label| self.look.proven.within(now, label, 0);
                            *now != any() && label.is_some_and(within)
                        });
                        let now = now.filter(|_| label.is_none());
                        if label.is_none() {
                            self.starts(name, value, at, &mut asked);
                        }
                        let now = now.and_then(|now| self.now(name, now, at));
                        let told = asked.was_told_in(value);
                        asked.forget(name);
                        told.then(|| asked.told.insert(name.clone()));
                        asked.types.extend(now.map(|now| (name.clone(), now)));
                        asked.given.extend(given.map(|now| (name.clone(), now)));
                        holds.then(|| asked.held.insert(name.clone()));
                        if let Some(promise) = promise {
                            asked.types.insert(name.clone(), promise);
                            asked.promised.insert(name.clone());
                        }
                    }
                }
            }
            Stmt::If { condition, body } => {
                self.boolean(condition, "if", at, &mut asked);
                let (under, after) = self.answers(condition, at, &asked);
                let under = self.body((body, &body.starts), at, under);
                return Some(match under {
                    Some(under) => under.or(&after),
                    None => after,
                });
            }
            Stmt::Assert(condition) => {
                self.boolean(condition, "assert", at, &mut asked);
                asked = self.answers(condition, at, &asked).0;
            }
            Stmt::Loop { over, body } => {
                if let Some(over) = over {
                    self.known(&over.iterable, at, &asked);
                    self.uses(&over.iterable, at, &mut asked);
                    let needs = "`loop … over` needs a list or an object";
                    self.used(
                        &over.iterable,
                        needs,
                        LISTS,
                        Sign::Statement,
                        at,
                        &mut asked,
                    );
                }
                // The second time round, what the first one did has been done.
                let element = over.as_ref().and_then(|over| {
                    let of = self.label(&over.iterable, at, &asked)?;
                    self.element(&of)
                });
                // What was asked about the list says more of each than the
                // list's own type does.
                let each = over.as_ref().and_then(|over| {
                    let now = self.typed(&over.iterable, at, &asked)?;
                    self.now(&over.value, self.look.proven.element(&now)?, at)
                });
                let told = over
                    .as_ref()
                    .filter(|over| asked.was_told_in(&over.iterable));
                self.changed(body, &mut asked);
                if let Some(over) = over {
                    asked.forget(&over.value);
                    asked.told.extend(told.map(|over| over.value.clone()));
                    over.key.iter().for_each(|key| asked.forget(key));
                    asked
                        .types
                        .extend(each.map(|each| (over.value.clone(), each)));
                    self.elements.push((&over.value, element));
                    self.lists.push((&over.value, self.own(&over.iterable, at)));
                }
                self.left.push(Vec::new());
                self.body((body, &body.starts), at, asked.clone());
                if over.is_some() {
                    self.elements.pop();
                    self.lists.pop();
                }
                let mut ways = self.left.pop().unwrap_or_default();
                if over.is_some() {
                    ways.push(asked);
                }
                return ways.into_iter().reduce(|a, b| a.or(&b));
            }
            Stmt::Break => {
                if let Some(ways) = self.left.last_mut() {
                    ways.push(asked);
                }
                return None;
            }
            Stmt::Continue => return None,
            Stmt::Return { value, .. } => {
                self.known(value, at, &asked);
                self.uses(value, at, &mut asked);
                let class = match value {
                    Expr::Object(_) => class_sent(value) == Some("Exception"),
                    _ => {
                        let typed = self.typed(value, at, &asked);
                        typed.is_some_and(|label| class_of(&label) == Some("Exception"))
                    }
                };
                if class {
                    let label = crate::failures::exception();
                    self.given(value, &label, "Exception", at, &mut asked);
                }
                return None;
            }
            Stmt::Emit {
                particle, target, ..
            } => {
                self.uses(particle, at, &mut asked);
                for target in self.look.listeners(particle, target.as_ref()) {
                    self.handed(particle, &target, at, &mut asked);
                }
            }
            Stmt::Send {
                particle,
                target,
                result,
                asked: takes_failure,
                ..
            } => {
                self.uses(particle, at, &mut asked);
                self.handed(particle, target, at, &mut asked);
                self.sent(&mut asked);
                let (alias, class) = match target {
                    EmitTarget::Module(alias) => (Some(Some(&**alias)), class_sent(particle)),
                    EmitTarget::Core => (Some(Some("core")), class_sent(particle)),
                    EmitTarget::Base => (None, None),
                    own => (Some(None), own.handler(particle).or(class_sent(particle))),
                };
                let answer = alias.and_then(|alias| {
                    let proven = &self.look.proven;
                    proven.answer(alias, class, *takes_failure)
                });
                match result {
                    Some(EmitResult::Whole(name)) => {
                        asked.forget(name);
                        if !takes_failure {
                            asked.went_up.insert(name.clone());
                        }
                        if let Some(answer) = answer {
                            asked.types.insert(name.clone(), answer);
                            asked.promised.insert(name.clone());
                        }
                    }
                    Some(EmitResult::Fields(fields)) => {
                        for field in fields {
                            asked.forget(&field.name);
                            let given = answer
                                .as_ref()
                                .filter(|_| field.annotation.is_none())
                                .and_then(|of| self.look.proven.field(of, &field.field));
                            if let Some(given) = given {
                                asked.types.insert(field.name.clone(), given);
                                asked.promised.insert(field.name.clone());
                            }
                        }
                    }
                    None => {}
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
        self.used(condition, &needs, BOOLEAN, Sign::Statement, at, asked);
    }

    /// Every place in `expr` where null cannot be, in the order it runs.
    fn uses(&mut self, expr: &Expr, at: &At<'_>, asked: &mut Asked) {
        match expr {
            Expr::Binary(left, op @ (BinOp::And | BinOp::Or), right) => {
                let needs = format!("'{}' needs booleans", op.symbol());
                self.uses(left, at, asked);
                self.used(left, &needs, BOOLEAN, Sign::Op(*op), at, asked);
                // The right side runs only for one answer of the left.
                let (yes, no) = self.answers(left, at, asked);
                let mut there = if *op == BinOp::And { yes } else { no };
                self.uses(right, at, &mut there);
                self.used(right, &needs, BOOLEAN, Sign::Op(*op), at, &mut there);
            }
            Expr::Binary(left, op, right) => {
                self.uses(left, at, asked);
                self.uses(right, at, asked);
                let needs = match op {
                    BinOp::Eq | BinOp::Ne => {
                        if let (of, Expr::Null) | (Expr::Null, of) = (&**left, &**right) {
                            self.never(of, &Label::Named("Null".to_string()), at, asked);
                        }
                        return;
                    }
                    _ => format!("'{}' takes no null", op.symbol()),
                };
                for (one, other) in [(left, right), (right, left)] {
                    // A list takes null, or anything, as one more element.
                    let takes = match op {
                        BinOp::Add if self.may_be_a_list(other, at, asked) => continue,
                        BinOp::Add => self.joined(other, at, asked),
                        _ => NUMBER.to_vec(),
                    };
                    self.used(one, &needs, &takes, Sign::Op(*op), at, asked);
                }
            }
            Expr::Unary(op, of) => {
                self.uses(of, at, asked);
                let (needs, takes, sign) = match op {
                    UnOp::Neg => ("'-' takes no null", NUMBER, Sign::Op(BinOp::Sub)),
                    UnOp::Not => ("'not' needs a boolean", BOOLEAN, Sign::Not),
                };
                self.used(of, needs, takes, sign, at, asked);
            }
            Expr::Is(of, test) => {
                self.uses(of, at, asked);
                self.never(of, &tested(test), at, asked);
            }
            Expr::Field(of, name) => {
                self.uses(of, at, asked);
                let needs = format!("`.{name}` needs an object");
                self.used(of, &needs, OBJECT, Sign::Statement, at, asked);
                self.read(of, name, at, asked);
            }
            Expr::Labelled(of, held) => {
                self.uses(of, at, asked);
                self.never(of, &held.label, at, asked);
            }
            Expr::SetAt { base, path, value } => {
                self.uses(value, at, asked);
                let mut part = (**base).clone();
                for key in path {
                    self.uses(key, at, asked);
                    let needs = "only a list or an object has parts to write";
                    self.used(&part, needs, LISTS, Sign::Statement, at, asked);
                    let takes = self.keys(&part, at, asked);
                    self.used(key, "null is no index", takes, Sign::Statement, at, asked);
                    part = Expr::Index(Box::new(part), Box::new(key.clone()));
                }
            }
            Expr::Index(of, key) => {
                self.uses(of, at, asked);
                let (needs, takes) = match **key {
                    Expr::Str(_) => ("null has no fields", OBJECT),
                    _ => ("null has no elements", ELEMENTS),
                };
                self.used(of, needs, takes, Sign::Statement, at, asked);
                self.uses(key, at, asked);
                let takes = self.keys(of, at, asked);
                self.used(key, "null is no index", takes, Sign::Statement, at, asked);
                if let Expr::Str(name) = &**key {
                    self.read(of, name, at, asked);
                }
            }
            Expr::LengthOf(of) => {
                self.uses(of, at, asked);
                self.used(of, "null has no length", RANGES, Sign::Statement, at, asked);
            }
            Expr::Slice { value, from, to } => {
                self.uses(value, at, asked);
                self.used(
                    value,
                    "null has no range",
                    RANGES,
                    Sign::Statement,
                    at,
                    asked,
                );
                for bound in [from, to] {
                    self.uses(bound, at, asked);
                    let needs = "a range goes from a number to a number";
                    self.used(bound, needs, NUMBER, Sign::Statement, at, asked);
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
                self.joins(left, label, to, at, asked);
                self.joins(right, label, to, at, asked);
            }
            _ => {
                if !self.nulls(value, label, to, at, asked) {
                    self.fits(value, label, to, at, asked);
                }
            }
        }
    }

    /// Tells of null in `value`, or in a part of it, where `label` takes none.
    /// Whether it is the value itself.
    fn nulls(
        &mut self,
        value: &Expr,
        label: &Label,
        to: &str,
        at: &At<'_>,
        asked: &mut Asked,
    ) -> bool {
        let label = self.look.types.resolve(label);
        if !self.look.types.admits_null(label) {
            let expects = in_a_sentence(&label.spelling());
            let needs = format!("'{to}' expects {expects}");
            if self.null(value, &needs, Sign::Statement, at, asked) {
                return true;
            }
        }
        self.parts(value, label, to, at, asked);
        false
    }

    /// `value`, joined to a list labelled `label`: a list like it, or one more
    /// element.
    fn joins(&mut self, value: &Expr, label: &Label, to: &str, at: &At<'_>, asked: &mut Asked) {
        let known = self.here(value, at, asked);
        let kinds = known.and_then(|known| self.kinds(&known));
        let list = |kind: &ValueKind| *kind == ValueKind::Array;
        match (label, kinds) {
            (Label::ArrayOf(element), Some(kinds)) if !kinds.iter().any(list) => {
                self.given(value, element, &format!("{to}[…]"), at, asked)
            }
            (_, Some(kinds)) if kinds.iter().all(list) => self.given(value, label, to, at, asked),
            // One or the other: the run looks.
            _ => {
                let expects = in_a_sentence(&label.spelling());
                let needs = format!("'{to}' expects {expects}");
                self.null(value, &needs, Sign::Statement, at, asked);
            }
        }
    }

    /// What `target` takes of a particle, held to what it is given.
    fn handed(&mut self, particle: &Expr, target: &EmitTarget, at: &At<'_>, asked: &mut Asked) {
        let class = target.handler(particle);
        let takes = class.and_then(|class| self.look.takes(class, target));
        if let (Some(takes), Expr::Object(_)) = (takes, particle) {
            let named = match target {
                EmitTarget::Module(alias) => format!("{}: ", crate::links::written(alias)),
                _ => String::new(),
            };
            let class = class.map_or("", crate::links::written);
            let named = format!("{named}{class}");
            self.given(particle, &takes, &named, at, asked);
        }
        self.sent_whole(particle, target, at, asked);
    }

    /// What an answer that is sent on as it is may not have for the handler
    /// that takes it.
    fn sent_whole(&mut self, value: &Expr, to: &EmitTarget, at: &At<'_>, asked: &mut Asked) {
        let label = self.promise(value, asked);
        let label = label.and_then(|()| self.value(&self.typed(value, at, asked)?));
        let class = label.as_ref().and_then(class_of);
        if let Some(takes) = class.and_then(|class| self.look.takes(class, to)) {
            let class = class.unwrap_or_default().to_string();
            self.parts(value, &takes, &class, at, asked);
        }
    }

    /// The same for a value handed on whole: each part that its own label
    /// says may be null, where the part it is given to may not.
    fn parts(&mut self, value: &Expr, label: &Label, to: &str, at: &At<'_>, asked: &mut Asked) {
        // A name without a label starts as null here and there, to be given a
        // value later; what is put in a list is there on purpose.
        let list = |own: &Label| self.look.types.kind_of(own) == Some(ValueKind::Array);
        let own = place(value).and_then(|_| {
            let label = self.label(value, at, asked);
            label.or_else(|| self.typed(value, at, asked).filter(list))
        });
        let Some(own) = own else {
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
                        self.nulls(&part, label, &format!("{to}.{key}"), at, asked);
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

    /// Tells of `expr`, used where only a value of one of the kinds in
    /// `takes` can be, when it may be another as well and nothing has asked.
    fn used(
        &mut self,
        expr: &Expr,
        needs: &str,
        takes: &[ValueKind],
        sign: Sign,
        at: &At<'_>,
        asked: &mut Asked,
    ) {
        if self.null(expr, needs, sign, at, asked) {
            return;
        }
        let Some(all) = self.here(expr, at, asked) else {
            return;
        };
        let types = self.look.types;
        let members = types.members(&all).into_iter();
        let meant: Vec<(&Label, Option<ValueKind>)> = members
            .filter(|one| !unmeant(one))
            .map(|one| (one, types.kind_of(one)))
            .filter(|(_, kind)| *kind != Some(ValueKind::Null))
            .collect();
        if meant.iter().any(|(one, _)| is_unsure(one)) {
            return;
        }
        let name = spelled(expr);
        if asked.was_told_in(expr) {
            return;
        }
        let named = named(&name);
        let one = |kinds: &[ValueKind]| {
            let kinds: Vec<&str> = kinds.iter().map(|kind| kind.name()).collect();
            kinds.join(" ∪ ")
        };
        // What is said of null says it in other words here.
        let needs = match (needs.strip_suffix("takes no null"), needs.contains("null")) {
            (Some(sign), _) => format!("{sign}takes {}", one(takes)),
            (None, true) => format!("this takes {}", one(takes)),
            (None, false) => needs.to_string(),
        };
        let expected = Some(one(takes));
        let (code, message) = if meant.iter().any(|(_, kind)| kind.is_none()) {
            asked.told.extend(place(expr));
            if let Some(own) = self.own(expr, at) {
                asked.told.insert(own.clone());
                if !self.look.settled.borrow_mut().insert(own.clone()) {
                    return;
                }
                let message = format!(
                    "{named} may be anything here, and {needs} — say what '{own}' is where it \
                     starts, `{own} ∈ … = …`, or ask first"
                );
                return self.tell_unasked("unasked-any", message, (&name, expected), sign, at);
            }
            let first = takes[0].name();
            let message = format!(
                "{named} may be anything here, and {needs} — ask first, {}",
                ways(&name, first)
            );
            ("unasked-any", message)
        } else {
            let (good, bad): (Vec<_>, Vec<_>) = meant
                .into_iter()
                .partition(|(_, kind)| kind.is_some_and(|kind| takes.contains(&kind)));
            let (Some((_, Some(first))), Some((_, Some(other)))) = (good.first(), bad.first())
            else {
                // What never fits is told of where operations are.
                return;
            };
            let message = format!(
                "{named} ∈ {} may be {} here, and {needs} — ask first, {}",
                types.told(&all),
                super::a(*other),
                ways(&name, first.name())
            );
            ("unasked-type", message)
        };
        asked.told.extend(place(expr));
        self.tell_unasked(code, message, (&name, expected), sign, at);
    }

    /// The file's own name `expr` is read from, when that may be anything and
    /// has no label to say what it is.
    fn own(&self, expr: &Expr, at: &At<'_>) -> Option<String> {
        match expr {
            Expr::Field(of, _) | Expr::Index(of, _) => self.own(of, at),
            Expr::Ident(name) => {
                let proven = &self.look.proven;
                let mut around = self.lists.iter().rev();
                match around.find(|(element, _)| element == name) {
                    Some((_, list)) => list.clone(),
                    None => {
                        let open = proven.is_top(name) && proven.label(name, at.function).is_none();
                        open.then(|| name.to_string())
                    }
                }
            }
            _ => None,
        }
    }

    /// Tells of `value`, which may be anything, given to `name`, which started
    /// with a value of a known type.
    fn starts(&mut self, name: &str, value: &Expr, at: &At<'_>, asked: &mut Asked) {
        let ever = self.look.proven.kept(value).cloned();
        let Some(ever) = ever.and_then(|ever| self.value(&ever)) else {
            return;
        };
        if asked.was_told_in(value) || self.here(value, at, asked) != Some(any()) {
            return;
        }
        let told = self.look.types.told(&ever);
        let of = spelled(value);
        let message = format!(
            "{} may be anything here, and '{name}' starts as {} — ask first, {}",
            named(&of),
            in_a_sentence(&told),
            ways(&of, &told)
        );
        asked.told.extend(place(value));
        let expected = Some(crate::entry::spelled(&ever, self.look.types));
        self.tell_unasked("unasked-any", message, (&of, expected), Sign::Statement, at);
    }

    /// What `+` can join to `other`.
    fn joined(&self, other: &Expr, at: &At<'_>, asked: &Asked) -> Vec<ValueKind> {
        use ValueKind::{Array, Boolean, Number, Object, String};
        let kinds = self.here(other, at, asked).and_then(|label| {
            let kinds = self.kinds(&label)?;
            let kinds = kinds.into_iter().filter(|kind| *kind != ValueKind::Null);
            Some(kinds.collect::<Vec<_>>())
        });
        let Some(kinds) = kinds else {
            return vec![Number, String, Array, Object];
        };
        let all = [Number, String, Boolean, Array, Object].into_iter();
        let joins = |one: ValueKind| kinds.iter().all(|other| crate::entry::joins(one, *other));
        let takes: Vec<ValueKind> = all.clone().filter(|one| joins(*one)).collect();
        match takes.is_empty() {
            true => all.collect(),
            false => takes,
        }
    }

    /// What an element of `of` is read by.
    fn keys(&self, of: &Expr, at: &At<'_>, asked: &Asked) -> &'static [ValueKind] {
        let kinds = self.here(of, at, asked).and_then(|of| self.kinds(&of));
        let object = |kind: &ValueKind| *kind == ValueKind::Object;
        let meant = kinds.unwrap_or_default().into_iter();
        let meant: Vec<ValueKind> = meant.filter(|kind| *kind != ValueKind::Null).collect();
        match (meant.iter().any(object), meant.iter().all(object)) {
            _ if meant.is_empty() => &[ValueKind::Number, ValueKind::String],
            (true, true) => &[ValueKind::String],
            (true, false) => &[ValueKind::Number, ValueKind::String],
            _ => NUMBER,
        }
    }

    /// Tells of `value`, given to a place labelled `label` that takes only
    /// some of what it can be.
    fn fits(&mut self, value: &Expr, label: &Label, to: &str, at: &At<'_>, asked: &mut Asked) {
        let whole = |known: &[&BTreeMap<String, Label>]| {
            let proven = &self.look.proven;
            proven.typed_whole(value, at.function, known)
        };
        let known = whole(&[&asked.types]);
        let settled = |known: &Option<Label>| {
            let misfit = |known: &Label| self.misfit(known, label, String::new(), 0);
            known.as_ref().is_some_and(|known| misfit(known).is_none())
        };
        if settled(&known) {
            return;
        }
        let known = whole(&[&asked.types, &asked.given]);
        // A name that is only ever one written value is that value.
        let written = match (value, &known) {
            (Expr::Ident(name), Some(known)) if !asked.types.contains_key(name) => {
                let only = self.look.proven.only(name, at.function);
                let only = only.and_then(|(only, from)| self.look.proven.type_of(only, from));
                only.filter(|_| self.look.types.kind_of(known).is_some())
            }
            _ => None,
        };
        let Some(own) = written.or(known) else {
            return;
        };
        let Some(misfit) = self.misfit(&own, label, String::new(), 0) else {
            return;
        };
        let (Misfit::Any(path) | Misfit::Of(path, _)) = &misfit;
        let name = format!("{}{path}", spelled(value));
        if asked.was_told_in(value) {
            return;
        }
        let named = named(&name);
        let to = format!("'{to}{path}'");
        let part = self.at(label, path).unwrap_or(label.clone());
        let expected = Some(crate::entry::spelled(&part, self.look.types));
        let expects = in_a_sentence(&part.spelling());
        let (code, may) = match &misfit {
            Misfit::Any(_) => ("unasked-any", "may be anything here".to_string()),
            Misfit::Of(_, of) => (
                "unasked-type",
                format!("is {} here", self.look.types.told(of)),
            ),
        };
        let message = format!(
            "{named} {may}, and {to} expects {expects} — ask first, {}",
            ways(&name, &expects)
        );
        if let Some(place) = place(value) {
            asked.told.insert(format!("{place}{path}"));
        }
        self.tell_unasked(code, message, (&name, expected), Sign::Statement, at);
    }

    /// The label of the part of a `label` at `path`, as `misfit` writes one.
    fn at(&self, label: &Label, path: &str) -> Option<Label> {
        let mut at = label.clone();
        for step in path.replace("[…]", ".[…]").split('.').skip(1) {
            at = match step {
                "[…]" => self.element(&at)?,
                // Of several types, that of the one with such a part.
                name => {
                    let types = self.look.types;
                    let mut members = types.members(&at).into_iter();
                    members.find_map(|one| match types.resolve(one) {
                        Label::ObjectOf(values) => Some((**values).clone()),
                        _ => self.look.proven.field(one, name),
                    })?
                }
            };
        }
        Some(at)
    }

    /// What of a value in `own` is not taken by a place labelled `label`, but
    /// for null and for what is told of as missing or one too many.
    fn misfit(&self, own: &Label, label: &Label, path: String, depth: usize) -> Option<Misfit> {
        let types = self.look.types;
        let any = |of: &Label| matches!(of, Label::Named(any) if any == "Any");
        let takes = types.members(label);
        if own == label || depth > DEEPEST || takes.iter().any(|one| any(one)) {
            return None;
        }
        for member in types.members(own) {
            if unmeant(member) || types.kind_of(member) == Some(ValueKind::Null) {
                continue;
            }
            if is_unsure(member) {
                continue;
            }
            if any(member) {
                match self.looks {
                    true => continue,
                    false => return Some(Misfit::Any(path)),
                }
            }
            if self.look.proven.within(member, label, 0) {
                continue;
            }
            let kind = types.kind_of(member);
            let mut found = Some(Misfit::Of(path.clone(), own.clone()));
            for one in takes.iter().filter(|one| types.kind_of(one) == kind) {
                found = self.part_misfit(member, one, &path, own, depth);
                if found.is_none() {
                    break;
                }
            }
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The same for two of one kind.
    fn part_misfit(
        &self,
        own: &Label,
        label: &Label,
        path: &str,
        all: &Label,
        depth: usize,
    ) -> Option<Misfit> {
        let types = self.look.types;
        let untold = |of: &Label| matches!(of, Label::Named(_));
        let (own_all, label_all) = (types.resolve(own), types.resolve(label));
        match (own_all, label_all) {
            (_, bare) if untold(bare) => None,
            (bare, Label::Value(_)) if untold(bare) => {
                Some(Misfit::Of(path.to_string(), all.clone()))
            }
            (Label::Value(one), Label::Value(other)) => {
                (one != other).then(|| Misfit::Of(path.to_string(), all.clone()))
            }
            // What it may lack reads as null, and `Any` takes that too.
            (bare, Label::Open(fields))
                if untold(bare) && fields.iter().all(|(_, label)| *label == any()) =>
            {
                None
            }
            // An `Object` or an `Array` of nobody knows what.
            (bare, _) if untold(bare) => (!self.looks).then(|| Misfit::Any(path.to_string())),
            (
                Label::Fields(own) | Label::Open(own),
                Label::Fields(fields) | Label::Open(fields),
            ) if class_of(own_all) == class_of(label_all) || class_of(label_all).is_none() => {
                fields.iter().find_map(|(name, label)| {
                    let (_, own) = own.iter().find(|(field, _)| field == name)?;
                    match self.misfit(own, label, format!("{path}.{name}"), depth + 1) {
                        // Of another class: the whole of it is not taken.
                        Some(Misfit::Of(_, of)) if name == "_class" && are_classes(&of) => {
                            Some(Misfit::Of(path.to_string(), all.clone()))
                        }
                        found => found,
                    }
                })
            }
            (
                Label::ArrayOf(own) | Label::ObjectOf(own),
                Label::ArrayOf(label) | Label::ObjectOf(label),
            ) => self.misfit(own, label, format!("{path}[…]"), depth + 1),
            (Label::Fields(own) | Label::Open(own), Label::ObjectOf(label)) => {
                own.iter().find_map(|(name, own)| {
                    self.misfit(own, label, format!("{path}.{name}"), depth + 1)
                })
            }
            (Label::Fields(_) | Label::Open(_), Label::Fields(_) | Label::Open(_)) => {
                Some(Misfit::Of(path.to_string(), all.clone()))
            }
            _ => None,
        }
    }

    /// What `name` is known to be once it is given a value in `now`, where that
    /// is less than all it is ever given.
    fn now(&self, name: &str, now: Label, at: &At<'_>) -> Option<Label> {
        if self.look.proven.shared().contains(name) {
            return None;
        }
        let ident = Expr::Ident(name.to_string());
        let ever = self.look.proven.type_of(&ident, at.function)?;
        (now != ever).then_some(now)
    }

    /// Tells of `expr`, used where null cannot be, when its label says it may
    /// be null and nothing has asked. Told once: past it, it was no null.
    fn null(
        &mut self,
        expr: &Expr,
        needs: &str,
        sign: Sign,
        at: &At<'_>,
        asked: &mut Asked,
    ) -> bool {
        let Some((name, label)) = self.open(expr, at, asked) else {
            return false;
        };
        if !asked.held.insert(name.clone()) {
            return false;
        }
        let label = match self.promise(expr, asked) {
            Some(()) => self.look.types.told(&label),
            None => in_a_sentence(&label.spelling()),
        };
        let ask = self.which(expr, at, asked).unwrap_or_else(|| {
            format!("ask first: `if {name} = null, …`, or `assert {name} ≠ null` where it never is")
        });
        let message = format!("'{name}' ∈ {label} may be null here, and {needs} — {ask}");
        self.tell_unasked("unasked-null", message, (&name, None), sign, at);
        true
    }

    /// The better question about a field that only some of the classes its
    /// value can be of have: which of them it is.
    fn which(&self, expr: &Expr, at: &At<'_>, asked: &Asked) -> Option<String> {
        let Expr::Field(value, field) = expr else {
            return None;
        };
        let of = place(value)?;
        let all = self.typed(value, at, asked)?;
        let members = self.look.types.members(&all);
        let having = members.iter().filter_map(|member| {
            let (Label::Fields(fields) | Label::Open(fields)) = member else {
                return None;
            };
            let (_, label) = fields.iter().find(|(name, _)| name == field)?;
            let class = class_of(member)?;
            (!self.look.types.admits_null(label)).then_some(class)
        });
        let having: Vec<&str> = having.collect();
        if having.is_empty() || having.len() == members.len() {
            return None;
        }
        let class = having.join(" ∪ ");
        Some(format!(
            "ask which '{of}' is first: `if {of} ∈ {class}, …`, or `assert {of} ∈ {class}` \
             where it always is"
        ))
    }

    fn tell_unasked(
        &mut self,
        code: &'static str,
        message: String,
        (name, expected): (&str, Option<String>),
        sign: Sign,
        at: &At<'_>,
    ) {
        let span = at.place.map(|place| {
            let sign = match sign {
                Sign::Statement => None,
                sign => self.look.sign(place, sign),
            };
            sign.unwrap_or(place)
        });
        self.found.push(Diagnostic {
            severity: Severity::Error,
            expected,
            ..self.look.doubt(code, message, Some(name), None, span, at)
        });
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
    fn open(&self, expr: &Expr, at: &At<'_>, asked: &Asked) -> Option<(String, Label)> {
        let name = place(expr)?;
        let label = self.label(expr, at, asked)?;
        let label = match label {
            Label::Union(mut members) => {
                members.retain(|member| !unmeant(member));
                Label::Union(members)
            }
            one => one,
        };
        let kinds = self.kinds(&label)?;
        (kinds.contains(&ValueKind::Null) && kinds.len() > 1).then_some((name, label))
    }

    /// The kinds a value in `label` may be of. `None` when it may be any.
    fn kinds(&self, label: &Label) -> Option<Vec<ValueKind>> {
        let types = self.look.types;
        let members = types.members(label).into_iter();
        let meant = members.filter(|member| !unmeant(member));
        meant.map(|member| types.kind_of(member)).collect()
    }

    /// Whether the type of `value` is somebody's promise, with no label on it.
    fn promise(&self, value: &Expr, asked: &Asked) -> Option<()> {
        match value {
            Expr::Ident(name) => asked.promised.contains(name).then_some(()),
            Expr::Field(of, _) => self.promise(of, asked),
            _ => None,
        }
    }

    /// All `value` can be here, where that is known.
    fn typed(&self, value: &Expr, at: &At<'_>, asked: &Asked) -> Option<Label> {
        let proven = &self.look.proven;
        proven.typed(value, at.function, &[&asked.types])
    }

    /// The same, with what each place was last given.
    fn here(&self, value: &Expr, at: &At<'_>, asked: &Asked) -> Option<Label> {
        let known = [&asked.types, &asked.given];
        self.look.proven.typed(value, at.function, &known)
    }

    /// The label written for `expr`: on the name, or in that label for a part.
    /// For what a handler answers, the type of that.
    fn label(&self, expr: &Expr, at: &At<'_>, asked: &Asked) -> Option<Label> {
        if self.promise(expr, asked).is_some() {
            return self.typed(expr, at, asked);
        }
        let label = match expr {
            Expr::Ident(name) => {
                let mut around = self.elements.iter().rev();
                match around.find(|(element, _)| element == name) {
                    Some((_, label)) => label.clone(),
                    None => self.look.written.label(name, at.function).cloned(),
                }
            }
            Expr::Field(of, name) => {
                let of = self.value(&self.label(of, at, asked)?)?;
                self.look.proven.field(&of, name)
            }
            _ => None,
        }?;
        let narrowed = place(expr).and_then(|place| asked.types.get(&place));
        Some(narrowed.cloned().unwrap_or(label))
    }

    /// What `label` says of a value that is not null.
    fn value(&self, label: &Label) -> Option<Label> {
        let null = Label::Named(ValueKind::Null.name().to_string());
        let mut members = self.look.types.members(label);
        members.retain(|member| !unmeant(member) && **member != null);
        match members.as_slice() {
            [] => None,
            [one] => Some((*one).clone()),
            _ => Some(Label::Union(members.into_iter().cloned().collect())),
        }
    }

    /// The label a list in `label` has for each of its elements.
    fn element(&self, label: &Label) -> Option<Label> {
        match self.value(label)? {
            Label::ArrayOf(element) => Some(*element),
            _ => None,
        }
    }

    /// Whether `expr` may be a list, as far as anyone knows.
    fn may_be_a_list(&self, expr: &Expr, at: &At<'_>, asked: &Asked) -> bool {
        let label = self.label(expr, at, asked);
        let label = label.or_else(|| self.typed(expr, at, asked));
        let kinds = label.and_then(|label| self.kinds(&label));
        kinds.is_none_or(|kinds| kinds.contains(&ValueKind::Array))
    }

    /// Whether `value` is no null. `None` when nobody says.
    fn holds(&self, value: &Expr, at: &At<'_>, asked: &Asked) -> Option<bool> {
        if place(value).is_some_and(|name| asked.held.contains(&name)) {
            return Some(true);
        }
        match value {
            Expr::Null => Some(false),
            Expr::Ident(_) | Expr::Field(..) | Expr::Index(..) => {
                let label = self.label(value, at, asked);
                let label = label.or_else(|| self.typed(value, at, asked))?;
                (label != Label::Named("Any".to_string()))
                    .then(|| !self.look.types.admits_null(&label))
            }
            Expr::Labelled(of, _) => self.holds(of, at, asked),
            // An operation answers with a value or not at all.
            _ => Some(true),
        }
    }

    /// What is known when `condition` is true, and when it is false.
    fn answers(&self, condition: &Expr, at: &At<'_>, asked: &Asked) -> (Asked, Asked) {
        let known = |expr: &Expr| {
            let mut asked = asked.clone();
            asked.held.extend(place(expr));
            asked
        };
        let nothing = || asked.clone();
        match condition {
            Expr::Binary(left, op @ (BinOp::Eq | BinOp::Ne), right) => {
                let none = Asked::default();
                let holds = |of: &Expr| self.holds(of, at, &none) == Some(true);
                let (same, other) = match (&**left, &**right) {
                    (Expr::Null, of) | (of, Expr::Null) => {
                        let null = Label::Named("Null".to_string());
                        let (yes, mut no) = self.narrowed(of, &null, at, asked);
                        no.held.extend(place(of));
                        (yes, no)
                    }
                    // `r._class = "Quotient"`, `r.kind = "a"`.
                    (Expr::Field(of, name), Expr::Str(class))
                    | (Expr::Str(class), Expr::Field(of, name))
                        if name == "_class" =>
                    {
                        self.narrowed(of, &tested(&IsTest::Class(class.clone())), at, asked)
                    }
                    // The same as something that is no null.
                    (l, r) if holds(r) => (known(l), nothing()),
                    (l, r) if holds(l) => (known(r), nothing()),
                    _ => (nothing(), nothing()),
                };
                let mut same = same;
                for (one, other) in [(left, right), (right, left)] {
                    self.same(one, other, at, asked, &mut same);
                }
                match op {
                    BinOp::Eq => (same, other),
                    _ => (other, same),
                }
            }
            Expr::Binary(left, BinOp::And, right) => {
                let (yes, no) = self.answers(left, at, asked);
                let (both, only) = self.answers(right, at, &yes);
                (both, no.or(&only))
            }
            Expr::Binary(left, BinOp::Or, right) => {
                let (yes, no) = self.answers(left, at, asked);
                let (only, neither) = self.answers(right, at, &no);
                (yes.or(&only), neither)
            }
            Expr::Unary(UnOp::Not, of) => {
                let (yes, no) = self.answers(of, at, asked);
                (no, yes)
            }
            Expr::Is(of, test) => {
                let label = tested(test);
                let (mut yes, mut no) = self.narrowed(of, &label, at, asked);
                match self.look.types.admits_null(&label) {
                    true => no.held.extend(place(of)),
                    false => yes.held.extend(place(of)),
                }
                (yes, no)
            }
            _ => (nothing(), nothing()),
        }
    }

    /// What may be anything is, where it is the same as `other`, what that is.
    fn same(&self, one: &Expr, other: &Expr, at: &At<'_>, asked: &Asked, same: &mut Asked) {
        let Some(place) = place(one) else {
            return;
        };
        let types = self.look.types;
        let open = |of: &Label| {
            types
                .members(of)
                .iter()
                .any(|one| types.kind_of(one).is_none())
        };
        let known = |of: &Expr| self.typed(of, at, asked);
        if let (Some(all), Some(is)) = (known(one), known(other)) {
            if open(&all) && !open(&is) {
                same.types.insert(place, is);
            }
        }
    }

    /// `asked`, where `value` is in `label`, and where it is not.
    fn narrowed(&self, value: &Expr, label: &Label, at: &At<'_>, asked: &Asked) -> (Asked, Asked) {
        let (mut yes, mut no) = (asked.clone(), asked.clone());
        let Some(place) = place(value) else {
            return (yes, no);
        };
        let types = self.look.types;
        let proven = &self.look.proven;
        // Every failure has what the language gives it.
        let failure = matches!(label, Label::Open(fields) if fields.len() == 1)
            && class_of(label) == Some("Exception");
        let failure = failure.then(crate::failures::exception);
        let label = failure.as_ref().unwrap_or(label);
        let Some(all) = self.typed(value, at, asked) else {
            let known = crate::entry::unsaid(label.clone());
            yes.types.insert(place, known);
            return (yes, no);
        };
        let members = types.members(&all);
        let mut inside = Vec::new();
        let mut outside = Vec::new();
        for member in members {
            let within = proven.within(member, label, 0);
            if within {
                inside.push(member.clone());
            } else {
                if types.meet(member, label) {
                    inside.push(proven.both(member, label, 0));
                }
                outside.push(member.clone());
            }
        }
        let set = |of: &mut Asked, members: Vec<Label>| match members.len() {
            // Never so: what is written there is not told of again.
            0 => {
                of.types.insert(place.clone(), any());
            }
            1 => {
                of.types
                    .extend(members.into_iter().map(|m| (place.clone(), m)));
            }
            _ => {
                of.types.insert(place.clone(), Label::Union(members));
            }
        };
        set(&mut yes, inside);
        set(&mut no, outside);
        (yes, no)
    }

    /// Tells of a question that is never true: `value` is never in `label`.
    fn never(&mut self, value: &Expr, label: &Label, at: &At<'_>, asked: &Asked) {
        let types = self.look.types;
        if let (Expr::Ident(name), Some("Exception")) = (value, class_of(label)) {
            if asked.went_up.contains(name) {
                let message = format!(
                    "'{name}' is never Exception here: a failure goes up from its send — ask \
                     about it in the lines straight under `send … get {name}`"
                );
                self.tell_never(message, name, None, at);
                return;
            }
        }
        let Some(all) = self.typed(value, at, asked) else {
            return;
        };
        if types.meet(&all, label) {
            return;
        }
        let wanted = match class_of(label) {
            Some("Exception") => "Exception".to_string(),
            _ => types.told(label),
        };
        let mut is = types.told(&all);
        let members = types.members(&all);
        for (more, unsaid) in [
            ("Null", crate::types::ABSENT),
            ("Exception", crate::types::FAILURE),
        ] {
            let has = |one: &&Label| matches!(one, Label::Named(name) if name == unsaid);
            if members.iter().any(has) && is.split(" ∪ ").all(|one| one != more) {
                is = match is.is_empty() {
                    true => more.to_string(),
                    false => format!("{is} ∪ {more}"),
                };
            }
        }
        let near = class_of(label).and_then(|class| {
            let failure = super::is_slip(class, "Exception").then(|| "Exception".to_string());
            failure.or_else(|| closest_name(&wanted, is.split(" ∪ ")))
        });
        let hint = match (&near, value) {
            (Some(near), _) => format!(" (try '{near}')"),
            (None, Expr::Ident(name))
                if wanted == "Null" && self.look.written.label(name, at.function).is_some() =>
            {
                " (write `∪ Null` in its label if it may be left out)".to_string()
            }
            _ => String::new(),
        };
        let name = spelled(value);
        let message = match name.as_str() {
            "…" => format!("{is} is never {wanted}"),
            _ => format!("'{name}' is never {wanted} here{hint} — all it can be is {is}"),
        };
        self.tell_never(message, &name, near, at);
    }

    fn tell_never(&mut self, message: String, name: &str, near: Option<String>, at: &At<'_>) {
        self.found.push(Diagnostic {
            severity: Severity::Error,
            ..self
                .look
                .doubt("never-true", message, Some(name), near, at.place, at)
        });
    }

    /// Tells of a field that `of` never has.
    fn read(&mut self, of: &Expr, name: &str, at: &At<'_>, asked: &Asked) {
        // A label closed against the field is told of where labels are.
        let root = place(of).and_then(|place| self.look.written.label(&place, at.function));
        if root.is_some_and(|label| matches!(self.look.types.resolve(label), Label::Fields(_))) {
            return;
        }
        let there = self
            .typed(of, at, asked)
            .and_then(|label| super::lacks(&label, name, self.look.types));
        if let Some(there) = there {
            let span = at
                .place
                .and_then(|place| super::read_span(self.look.origin, place, name));
            let what = format!("'{}'", spelled(of));
            let missing = self.look.missing(&what, name, &there, span, at);
            self.found.push(missing);
        }
    }

    /// An emit runs a handler, which may give the file's own names something
    /// else.
    fn sent(&self, asked: &mut Asked) {
        for name in self.look.proven.shared() {
            asked.unsure(name);
        }
    }

    /// Forgets each name that `body` gives anew.
    fn changed(&self, body: &[Stmt], asked: &mut Asked) {
        for statement in body {
            match statement {
                Stmt::Assign { name, .. } => asked.forget(name),
                Stmt::Send { result, .. } => {
                    self.sent(asked);
                    match result {
                        Some(EmitResult::Whole(name)) => asked.forget(name),
                        Some(EmitResult::Fields(fields)) => {
                            fields.iter().for_each(|field| asked.forget(&field.name))
                        }
                        None => {}
                    }
                }
                Stmt::If { body, .. } | Stmt::Loop { body, .. } | Stmt::OnFailure { body, .. } => {
                    self.changed(body, asked)
                }
                _ => {}
            }
        }
    }
}

const BOOLEAN: &[ValueKind] = &[ValueKind::Boolean];
const NUMBER: &[ValueKind] = &[ValueKind::Number];
const OBJECT: &[ValueKind] = &[ValueKind::Object];
/// What `loop … over` goes through, and what has parts to write.
const LISTS: &[ValueKind] = &[ValueKind::Array, ValueKind::Object];
/// What has a length, and a range.
const RANGES: &[ValueKind] = &[ValueKind::Array, ValueKind::String];
/// What `[i]` reads.
const ELEMENTS: &[ValueKind] = &[ValueKind::Array, ValueKind::Object, ValueKind::String];

fn named(name: &str) -> String {
    match name.starts_with('…') {
        true => "a value".to_string(),
        false => format!("'{name}'"),
    }
}

/// How a program asks whether `name` is in `label`.
fn ways(name: &str, label: &str) -> String {
    match name.contains('…') {
        true => format!("or say that it is one with `… as {label}`"),
        false => {
            format!("`if {name} ∈ {label}, …`, or say that it is one: `{name} as {label}`")
        }
    }
}

/// Whether every class in `label` is written out.
fn are_classes(label: &Label) -> bool {
    match label {
        Label::Union(members) => members.iter().all(are_classes),
        Label::Value(LabelValue::Str(_)) => true,
        _ => false,
    }
}

fn is_unsure(label: &Label) -> bool {
    matches!(label, Label::Named(name) if name == UNSURE)
}

/// The set a question asks about.
fn tested(test: &IsTest) -> Label {
    match test {
        IsTest::Kind(kind) => Label::Named(kind.name().to_string()),
        IsTest::Class(class) => {
            let class = Label::Value(LabelValue::Str(class.clone()));
            Label::Open(vec![("_class".to_string(), class)])
        }
        IsTest::Label(label) => label.clone(),
    }
}

/// Whether `known` is `name`, or a part of it.
fn is_of(known: &str, name: &str) -> bool {
    known
        .strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Asked {
    /// `name` is given anew: nothing is known of it, or of its parts.
    fn forget(&mut self, name: &str) {
        self.held.retain(|known| !is_of(known, name));
        self.unsure(name);
    }

    /// Whether `expr`, or what it is a part of, was told of already.
    fn was_told_in(&self, expr: &Expr) -> bool {
        match (place(expr), expr) {
            (Some(place), _) => self.told.iter().any(|told| is_of(&place, told)),
            (None, Expr::Field(of, _) | Expr::Index(of, _)) => self.was_told_in(of),
            _ => false,
        }
    }

    /// It is no more than what it can be anywhere.
    fn unsure(&mut self, name: &str) {
        self.types.retain(|known, _| !is_of(known, name));
        self.given.retain(|known, _| !is_of(known, name));
        self.promised.retain(|known| !is_of(known, name));
        self.went_up.remove(name);
        self.told.retain(|known| !is_of(known, name));
    }

    /// What is known where either may be so.
    fn or(&self, other: &Asked) -> Asked {
        let both = |ones: &BTreeMap<String, Label>, others: &BTreeMap<String, Label>| {
            let both = ones.iter().filter_map(|(place, one)| {
                let two = others.get(place)?;
                let both = match one == two {
                    true => one.clone(),
                    false => crate::entry::union(vec![one.clone(), two.clone()]),
                };
                Some((place.clone(), both))
            });
            both.collect()
        };
        Asked {
            held: &self.held & &other.held,
            types: both(&self.types, &other.types),
            given: both(&self.given, &other.given),
            promised: &self.promised & &other.promised,
            told: &self.told & &other.told,
            went_up: &self.went_up & &other.went_up,
        }
    }
}
