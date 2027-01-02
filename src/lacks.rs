// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What a label asks for and a value never gives it, however the value got
//! there: `send p to this`, where `p` is only ever a `Point { x = 1 }`.
//!
//! A value written out at the label is `diagnostics.rs`'s to check. This one
//! was written somewhere else in the file and is known by following it
//! (`entry.rs`, `written`). Only what is certain is told of: each thing the
//! value can be lacks a field, has one too many, or holds something else. In
//! a union null is passed over, as what is not set yet, and so is the
//! Exception any handler may answer.

use crate::ast::{Expr, FieldKey, Label, LabelValue, ValueKind};
use crate::diagnostics::{spelled, How, Place, Step};
use crate::entry::{failed, unmeant, Proof};
use crate::types::Types;

/// One part of a value that is not in the label.
#[derive(Clone)]
pub(crate) struct Lack {
    pub how: How,
    /// The value it is in, or not in, and the way there from that: `p`,
    /// `.at.y`.
    pub of: String,
    pub path: String,
    /// The field of the label asked about that it is, or is in.
    pub field: String,
    /// What it should hold; for a field too many, the label with no place
    /// for it.
    pub label: Label,
    /// What is there, where it is the wrong thing.
    pub actual: String,
    /// Where that label is written: a `type`'s, or the one asked about.
    pub place: Option<Place>,
    pub steps: Vec<Step>,
}

impl Lack {
    fn new(how: How, label: &Label, actual: String) -> Lack {
        Lack {
            how,
            of: String::new(),
            path: String::new(),
            field: String::new(),
            label: label.clone(),
            actual,
            place: None,
            steps: Vec::new(),
        }
    }

    /// `label` is given something of the type `given`.
    fn wrong(given: &Label, label: &Label) -> Lack {
        match is_null(given) {
            true => Lack::new(How::Null, label, given.spelling()),
            false => Lack::new(How::Wrong, label, given.spelling()),
        }
    }

    fn unnamed(name: &str, label: &Label) -> Lack {
        let mut lack = Lack::new(How::Unnamed, label, String::new());
        lack.path = format!(".{name}");
        lack.field = name.to_string();
        lack
    }

    fn within(mut self, name: &str) -> Lack {
        self.path.insert_str(0, &format!(".{name}"));
        self.at(name)
    }

    fn at(mut self, name: &str) -> Lack {
        self.field = name.to_string();
        self.step(Step::Field(name.to_string()))
    }

    fn of(mut self, value: &Expr) -> Lack {
        if self.of.is_empty() {
            self.of = spelled(value);
        }
        self
    }

    /// `within` the field `name`, but for what is told of by a name of its own.
    fn within_unless_named(self, name: &str) -> Lack {
        match self.of.is_empty() {
            true => self.within(name),
            false => self.at(name),
        }
    }

    fn step(mut self, step: Step) -> Lack {
        if self.place.is_none() {
            self.steps.insert(0, step);
        }
        self
    }

    /// Found in `label`: written at the `type` it names, if it names one.
    fn labelled(mut self, label: &Label) -> Lack {
        if let (Label::Named(name), None) = (label, &self.place) {
            self.place = Some(Place::Type(name.clone()));
        }
        self
    }
}

/// What of `label` the `value` given never holds to. What an object or a list
/// written here holds is looked at part by part; what is wrong with the
/// written part itself is `diagnostics.rs`'s to tell.
pub(crate) fn lacks(value: &Expr, label: &Label, proof: &Proof<'_>, from: usize) -> Vec<Lack> {
    walked(value, label, proof, from, true, 0)
}

/// `here`: written at the label, and not somewhere else and named.
fn walked(
    value: &Expr,
    label: &Label,
    proof: &Proof<'_>,
    from: usize,
    here: bool,
    depth: usize,
) -> Vec<Lack> {
    let types = proof.types();
    if depth > 24 {
        return Vec::new();
    }
    let inner = |value: &Expr, label: &Label| walked(value, label, proof, from, here, depth + 1);
    match (value, types.resolve(label)) {
        (_, Label::Named(any)) if any == "Any" => Vec::new(),
        // A name for one value and nothing else is that value.
        (Expr::Ident(name), _) if proof.only(name, from).is_some() => {
            let (written, at) = proof.only(name, from).expect("just seen");
            let found = walked(written, label, proof, at, false, depth + 1);
            found.into_iter().map(|lack| lack.of(value)).collect()
        }
        (Expr::Object(literal), resolved @ (Label::Fields(fields) | Label::Open(fields))) => {
            let mut found = Vec::new();
            let computed = literal.iter().any(|(key, _)| key.as_literal().is_none());
            for (name, wants) in fields {
                let given = literal
                    .iter()
                    .find(|(key, _)| key.as_literal() == Some(name));
                match given {
                    Some((_, value)) => {
                        let lacks = inner(value, wants).into_iter();
                        found.extend(lacks.map(|lack| match here {
                            true => lack.at(name).labelled(label),
                            false => lack.within_unless_named(name).labelled(label),
                        }));
                    }
                    None if here || computed || types.admits_null(wants) => {}
                    None => {
                        let lack = Lack::new(How::Missing, wants, String::new());
                        found.push(lack.within(name).labelled(label));
                    }
                }
            }
            if !here && matches!(resolved, Label::Fields(_)) {
                let more = literal.iter().filter_map(|(key, _)| match key {
                    FieldKey::Literal(key) => Some(key),
                    FieldKey::Computed(_) => None,
                });
                let more = more.filter(|key| *key != "_class" && !has(fields, key));
                found.extend(more.map(|key| Lack::unnamed(key, label).labelled(label)));
            }
            found
        }
        (Expr::Array(items), Label::ArrayOf(element)) => {
            let items = items.iter().enumerate();
            let found = items.flat_map(|(at, item)| {
                let found = inner(item, element).into_iter();
                found.map(move |mut lack| {
                    if !here && lack.of.is_empty() {
                        lack.path.insert_str(0, &format!("[{at}]"));
                    }
                    lack
                })
            });
            found
                .map(|lack| lack.step(Step::Element).labelled(label))
                .collect()
        }
        // In one of several: said of the one it is nearest to.
        (Expr::Object(_) | Expr::Array(_), Label::Union(choices)) if !here => {
            let mut nearest = Vec::new();
            for choice in choices {
                let found = inner(value, choice);
                if found.is_empty() {
                    return Vec::new();
                }
                let deeper = |found: &[Lack]| found.iter().any(|lack| !lack.path.is_empty());
                if nearest.is_empty() || deeper(&found) && !deeper(&nearest) {
                    nearest = found;
                }
            }
            nearest
        }
        (Expr::Object(_) | Expr::Array(_), _) if here => Vec::new(),
        (Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null, _) if here => Vec::new(),
        _ => {
            let Some(given) = proof.type_of(value, from) else {
                return Vec::new();
            };
            let found = all_lack(&given, label, types, 0).into_iter();
            // What is in a value written somewhere else is told of as part
            // of that; a name in it, or one here, as itself.
            let own = here || matches!(value, Expr::Ident(_) | Expr::Field(..) | Expr::Index(..));
            found
                .map(|lack| if own { lack.of(value) } else { lack })
                .collect()
        }
    }
}

fn may_be_left_out(label: &Label) -> bool {
    match label {
        Label::Union(members) => members.iter().any(may_be_left_out),
        Label::Named(name) => name == crate::types::LEFT_OUT,
        _ => false,
    }
}

fn has(fields: &[(String, Label)], name: &str) -> bool {
    fields.iter().any(|(field, _)| field == name)
}

/// The labelled fields that one of the things `value` can be never has.
pub(crate) fn member_lacks(
    value: &Expr,
    member: &Label,
    label: &Label,
    types: &Types,
) -> Vec<Lack> {
    let found = one_lacks(member, label, types, 0).into_iter();
    found.map(|lack| lack.of(value)).collect()
}

/// What the kinds of value in `given` are, but for null and a failure.
pub(crate) fn members<'a>(given: &'a Label, types: &'a Types) -> Vec<&'a Label> {
    let mut all = types.members(given);
    all.retain(|one| !unmeant(one) && !is_null(one));
    all
}

fn is_null(label: &Label) -> bool {
    matches!(label, Label::Named(name) if name == ValueKind::Null.name())
}

/// What a value in `given` lacks of `label`, if all of them lack something:
/// said of the first.
fn all_lack(given: &Label, label: &Label, types: &Types, depth: usize) -> Vec<Lack> {
    if is_null(given) && !types.admits_null(label) {
        return vec![Lack::wrong(given, label)];
    }
    let all = types.members(given);
    if depth > 24 || types.admits_null(given) && types.admits_null(label) {
        return Vec::new();
    }
    let fails = all.iter().find(|one| failed(one));
    if fails.is_some_and(|one| one_lacks(types.resolve(one), label, types, depth).is_empty()) {
        return Vec::new();
    }
    let mut first = Vec::new();
    for member in members(given, types) {
        let found = one_lacks(member, label, types, depth);
        if found.is_empty() {
            return Vec::new();
        }
        if first.is_empty() {
            first = found;
        }
    }
    first
}

fn one_lacks(member: &Label, label: &Label, types: &Types, depth: usize) -> Vec<Lack> {
    if depth > 24 {
        return Vec::new();
    }
    let other = |kind: ValueKind| types.kind_of(member).is_some_and(|is| is != kind);
    let found = match types.resolve(label) {
        Label::Named(name) => match ValueKind::parse(name) {
            Some(kind) if other(kind) => vec![Lack::wrong(member, label)],
            _ => Vec::new(),
        },
        Label::Value(wants) => match member {
            Label::Value(is) if is != wants => vec![Lack::wrong(member, label)],
            _ if other(wants.kind()) => vec![Lack::wrong(member, label)],
            _ => Vec::new(),
        },
        Label::Fields(_) | Label::Open(_) | Label::ObjectOf(_) if other(ValueKind::Object) => {
            vec![Lack::wrong(member, label)]
        }
        // What is in a list may not be there yet: only that it is one.
        Label::ArrayOf(_) if other(ValueKind::Array) => vec![Lack::wrong(member, label)],
        resolved @ (Label::Fields(asked) | Label::Open(asked)) => {
            let Label::Fields(given) = member else {
                return Vec::new();
            };
            let mut found = Vec::new();
            for (name, label) in asked {
                match given.iter().find(|(field, _)| field == name) {
                    Some((_, given)) => {
                        let lacks = all_lack(given, label, types, depth + 1);
                        found.extend(lacks.into_iter().map(|lack| lack.within(name)))
                    }
                    None if types.admits_null(label) => {}
                    None => {
                        found.push(Lack::new(How::Missing, label, String::new()).within(name));
                    }
                }
            }
            if matches!(resolved, Label::Fields(_)) {
                // One that only some of a handler's answers have may not be there.
                let sure = given.iter().filter(|(_, label)| !may_be_left_out(label));
                let more = sure.map(|(name, _)| name);
                let more = more.filter(|name| *name != "_class" && !has(asked, name));
                found.extend(more.map(|name| Lack::unnamed(name, label)));
            }
            found
        }
        Label::Union(choices) => {
            let mut nearest: Vec<Lack> = Vec::new();
            for choice in choices {
                let found = one_lacks(member, choice, types, depth + 1);
                if found.is_empty() {
                    return Vec::new();
                }
                // Not of that kind at all: the whole of it is not in there.
                if found.iter().all(|lack| lack.path.is_empty()) {
                    continue;
                }
                if nearest.is_empty() || class_of(member) == class_of(types.resolve(choice)) {
                    nearest = found;
                }
            }
            match nearest.is_empty() {
                true => vec![Lack::wrong(member, label)],
                false => nearest,
            }
        }
        _ => Vec::new(),
    };
    found.into_iter().map(|lack| lack.labelled(label)).collect()
}

/// The one class of an object, where that is known.
pub(crate) fn class_of(label: &Label) -> Option<&str> {
    let (Label::Fields(fields) | Label::Open(fields)) = label else {
        return None;
    };
    match fields.iter().find(|(name, _)| name == "_class") {
        Some((_, Label::Value(LabelValue::Str(class)))) => Some(class),
        _ => None,
    }
}

/// Each class a particle in `label` can be of, where they are written out.
pub(crate) fn classes_of(label: &Label) -> Vec<&str> {
    let (Label::Fields(fields) | Label::Open(fields)) = label else {
        return Vec::new();
    };
    let class = |of: &'_ Label| matches!(of, Label::Value(LabelValue::Str(_)));
    match fields.iter().find(|(name, _)| name == "_class") {
        Some((_, Label::Value(LabelValue::Str(class)))) => vec![class],
        Some((_, Label::Union(classes))) if classes.iter().all(class) => classes
            .iter()
            .filter_map(|class| match class {
                Label::Value(LabelValue::Str(class)) => Some(class.as_str()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}
