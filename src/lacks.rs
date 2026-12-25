// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! A field a label asks for and a value never has, however the value got
//! there: `emit p to this`, where `p` is only ever a `Point { x = 1 }`.
//!
//! A value written out at the label is `diagnostics.rs`'s to check. This one
//! was written somewhere else in the file and is known by following it
//! (`entry.rs`, `written`). Only what is certain is told of: each thing the
//! value can be lacks the field. Null is passed over, as what is not set yet,
//! and so is the Exception any handler may answer.

use crate::ast::{Expr, Label, LabelValue, ValueKind};
use crate::diagnostics::{spelled, Place, Step};
use crate::entry::{exception, Proof};
use crate::types::Types;

/// One field that is not there.
#[derive(Clone)]
pub(crate) struct Lack {
    /// The value it is not in, and the way there from that: `p`, `.at.y`.
    pub of: String,
    pub path: String,
    /// The field of the label asked about that it is, or is in.
    pub field: String,
    /// What it should hold.
    pub label: Label,
    /// Where that label is written: a `type`'s, or the one asked about.
    pub place: Option<Place>,
    pub steps: Vec<Step>,
}

impl Lack {
    fn within(mut self, name: &str) -> Lack {
        self.path.insert_str(0, &format!(".{name}"));
        self.at(name)
    }

    fn at(mut self, name: &str) -> Lack {
        self.field = name.to_string();
        self.step(Step::Field(name.to_string()))
    }

    fn of(mut self, value: &Expr) -> Lack {
        self.of = spelled(value);
        self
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

/// The labelled fields that `value` never has. What an object or a list
/// written here holds is looked at part by part.
pub(crate) fn lacks(value: &Expr, label: &Label, proof: &Proof<'_>, from: usize) -> Vec<Lack> {
    let types = proof.types();
    match (value, types.resolve(label)) {
        (Expr::Object(literal), Label::Fields(fields) | Label::Open(fields)) => {
            let mut found = Vec::new();
            for (name, inner) in fields {
                let given = literal
                    .iter()
                    .find(|(key, _)| key.as_literal() == Some(name));
                if let Some((_, value)) = given {
                    let lacks = lacks(value, inner, proof, from).into_iter();
                    found.extend(lacks.map(|lack| lack.at(name).labelled(label)));
                }
            }
            found
        }
        (Expr::Array(items), Label::ArrayOf(element)) => items
            .iter()
            .flat_map(|item| lacks(item, element, proof, from))
            .map(|lack| lack.step(Step::Element).labelled(label))
            .collect(),
        (Expr::Object(_) | Expr::Array(_), _) => Vec::new(),
        _ => {
            let Some(given) = proof.type_of(value, from) else {
                return Vec::new();
            };
            let found = all_lack(&given, label, types, 0).into_iter();
            found.map(|lack| lack.of(value)).collect()
        }
    }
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
pub(crate) fn members(given: &Label) -> Vec<&Label> {
    let all = match given {
        Label::Union(members) => members.as_slice(),
        one => std::slice::from_ref(one),
    };
    let failure = exception();
    let counts = |one: &&Label| **one != failure && !is_null(one);
    all.iter().filter(counts).collect()
}

fn is_null(label: &Label) -> bool {
    matches!(label, Label::Named(name) if name == ValueKind::Null.name())
}

/// What a value in `given` lacks of `label`, if all of them lack something:
/// said of the first.
fn all_lack(given: &Label, label: &Label, types: &Types, depth: usize) -> Vec<Lack> {
    let may_be_null = matches!(given, Label::Union(members) if members.iter().any(is_null));
    if depth > 24 || may_be_null && types.admits_null(label) {
        return Vec::new();
    }
    let failure = exception();
    let may_fail = matches!(given, Label::Union(members) if members.contains(&failure));
    if may_fail && one_lacks(&failure, label, types, depth).is_empty() {
        return Vec::new();
    }
    let mut first = Vec::new();
    for member in members(given) {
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
    let Label::Fields(has) = member else {
        return Vec::new();
    };
    let found = match types.resolve(label) {
        Label::Fields(asked) | Label::Open(asked) => {
            let mut found = Vec::new();
            for (name, label) in asked.iter().filter(|(name, _)| name != "_class") {
                match has.iter().find(|(field, _)| field == name) {
                    Some((_, given)) => found.extend(
                        all_lack(given, label, types, depth + 1)
                            .into_iter()
                            .map(|lack| lack.within(name)),
                    ),
                    None if types.admits_null(label) => {}
                    None => found.push(
                        Lack {
                            of: String::new(),
                            path: String::new(),
                            field: String::new(),
                            label: label.clone(),
                            place: None,
                            steps: Vec::new(),
                        }
                        .within(name),
                    ),
                }
            }
            found
        }
        Label::Union(choices) => {
            let mut nearest = Vec::new();
            for choice in choices {
                // Not an object: the value is not that one.
                let other = types.kind_of(choice);
                if other.is_some_and(|kind| kind != ValueKind::Object) {
                    continue;
                }
                let found = one_lacks(member, choice, types, depth + 1);
                if found.is_empty() {
                    return Vec::new();
                }
                if nearest.is_empty() || class_of(member) == class_of(types.resolve(choice)) {
                    nearest = found;
                }
            }
            nearest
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
