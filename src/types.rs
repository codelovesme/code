// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Data types as sets of values (ticket 123).
//!
//! A label (`ast::Label`) names a set of values: one of the six types, `Any`,
//! an object with these fields, a list of these, one of several (`∪`), or
//! just one value (`"red"`). `type Name = <label>` gives one a name, so a
//! label can say `Color`, and a type can contain itself (`Element`'s
//! children are elements). `Particle` is predefined: the objects with a
//! `_class` field. A name no `type` declares is no type, and a program that
//! writes one where a type belongs is refused (`verify.rs`): which class a
//! particle has is `is`'s to ask.
//!
//! The names are the whole program's: a gene's `type` is its app's too.

use std::collections::{HashMap, HashSet};

use crate::ast::{Label, LabelValue, Program, Stmt, ValueKind};

/// Every `type` the program declares, by name, with the predefined ones.
#[derive(Debug, Clone, Default)]
pub struct Types {
    defs: HashMap<String, Label>,
}

impl Types {
    /// The types `program` declares, its linked files' included. A name
    /// declared twice is the first one's (`duplicates` finds them).
    pub fn of(program: &Program) -> Types {
        let mut types = Types::predefined();
        types.collect(&program.statements);
        types
    }

    /// Only the predefined types.
    pub fn predefined() -> Types {
        let mut defs = HashMap::new();
        defs.insert(
            "Particle".to_string(),
            Label::Open(vec![(
                "_class".to_string(),
                Label::Named("String".to_string()),
            )]),
        );
        Types { defs }
    }

    fn collect(&mut self, statements: &[Stmt]) {
        for statement in statements {
            match statement {
                Stmt::TypeDef { name, label } => {
                    self.defs
                        .entry(name.clone())
                        .or_insert_with(|| label.clone());
                }
                Stmt::Import { body, .. } => self.collect(body),
                _ => {}
            }
        }
    }

    /// The names declared more than once in `statements` and the files they
    /// link — each a mistake `code check` reports.
    pub fn duplicates(program: &Program) -> Vec<String> {
        fn walk(statements: &[Stmt], seen: &mut HashSet<String>, twice: &mut Vec<String>) {
            for statement in statements {
                match statement {
                    Stmt::TypeDef { name, .. } => {
                        let predefined = Types::predefined().defs.contains_key(name);
                        if (predefined || !seen.insert(name.clone())) && !twice.contains(name) {
                            twice.push(name.clone());
                        }
                    }
                    Stmt::Import { body, .. } => walk(body, seen, twice),
                    _ => {}
                }
            }
        }
        let mut twice = Vec::new();
        walk(&program.statements, &mut HashSet::new(), &mut twice);
        twice
    }

    /// What is wrong with the program's `type`s, if anything — the first of:
    /// a name defined twice (or a predefined one defined again), and a type
    /// that reaches itself without going inside a value (`type A = A ∪
    /// String`), which no value could ever be checked against: asking would
    /// never end. Both backends refuse such a program (`verify.rs`). With the
    /// name of the type it is about.
    pub fn problem(program: &Program) -> Option<(String, String)> {
        if let Some(name) = Types::duplicates(program).first() {
            let message = format!(
                "type '{name}' is defined more than once — a type's name is the whole program's"
            );
            return Some((message, name.to_string()));
        }
        let types = Types::of(program);
        let mut names: Vec<&String> = types.defs.keys().collect();
        names.sort();
        names.into_iter().find_map(|name| {
            types
                .reaches_unguarded(&types.defs[name], name, &mut HashSet::new())
                .then(|| {
                    let message = format!(
                        "type '{name}' is itself without anything around it — a type may \
                         contain itself only inside a list or an object, as an element's \
                         children are elements"
                    );
                    (message, name.clone())
                })
        })
    }

    /// Whether `label` reaches `target` by names and unions alone.
    fn reaches_unguarded(&self, label: &Label, target: &str, seen: &mut HashSet<String>) -> bool {
        match label {
            Label::Named(name) if name == target => true,
            Label::Named(name) => match self.defs.get(name) {
                Some(def) if seen.insert(name.clone()) => self.reaches_unguarded(def, target, seen),
                _ => false,
            },
            Label::Union(members) => members
                .iter()
                .any(|m| self.reaches_unguarded(m, target, seen)),
            _ => false,
        }
    }

    /// Whether `name` is a type: one of the six, `Any`, `Particle`, or one the
    /// program declares.
    pub fn is_type(&self, name: &str) -> bool {
        name == "Any" || ValueKind::parse(name).is_some() || self.defs.contains_key(name)
    }

    /// The names the program declares, and `Particle`.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.defs.keys().map(String::as_str)
    }

    /// What a `type` name stands for, or `None` when no `type` declares it.
    pub fn get(&self, name: &str) -> Option<&Label> {
        self.defs.get(name)
    }

    /// `label` with a declared name replaced by what it stands for, once —
    /// a type's own parts are resolved as they are reached.
    pub fn resolve<'a>(&'a self, label: &'a Label) -> &'a Label {
        let mut at = label;
        let mut seen = HashSet::new();
        while let Label::Named(name) = at {
            match self.defs.get(name) {
                Some(next) if seen.insert(name.as_str()) => at = next,
                _ => break,
            }
        }
        at
    }

    /// The one of the six types every value `label` admits is, or `None`
    /// when it admits more than one (or `Any`). A particle class is Object.
    pub fn kind_of(&self, label: &Label) -> Option<ValueKind> {
        self.kind_within(label, &mut HashSet::new())
    }

    fn kind_within(&self, label: &Label, seen: &mut HashSet<String>) -> Option<ValueKind> {
        match label {
            Label::Named(name) if name == "Any" => None,
            Label::Named(name) => {
                if let Some(kind) = ValueKind::parse(name) {
                    return Some(kind);
                }
                match self.defs.get(name) {
                    Some(def) if seen.insert(name.clone()) => self.kind_within(def, seen),
                    // A type reached again inside itself adds nothing new.
                    Some(_) => None,
                    None => None,
                }
            }
            Label::Fields(_) | Label::Open(_) | Label::ObjectOf(_) => Some(ValueKind::Object),
            Label::ArrayOf(_) => Some(ValueKind::Array),
            Label::Value(value) => Some(value.kind()),
            Label::Union(members) => {
                let mut kinds = members
                    .iter()
                    .map(|m| self.kind_within(m, &mut seen.clone()));
                let first = kinds.next()??;
                kinds.all(|k| k == Some(first)).then_some(first)
            }
        }
    }

    /// Whether `label` admits null, and so a field that has it may be left
    /// out: `Null`, `Any`, or a union with one of them in it.
    pub fn admits_null(&self, label: &Label) -> bool {
        self.contains(label, &crate::value::Value::Null)
    }

    /// Whether `value` is in the set `label` names — `∈` at run time. null
    /// is in `Null` and `Any` only, on its own or as a part, and a field left
    /// out is one that holds null.
    pub fn contains(&self, label: &Label, value: &crate::value::Value) -> bool {
        use crate::value::Value;
        match label {
            Label::Named(name) => match name.as_str() {
                "Any" => true,
                _ if ValueKind::parse(name).is_some() => {
                    ValueKind::parse(name) == Some(value_kind(value))
                }
                _ => match self.defs.get(name) {
                    Some(def) => self.contains(def, value),
                    None => false,
                },
            },
            Label::Value(expected) => match (expected, value) {
                (LabelValue::Str(a), Value::Str(b)) => a.as_str() == &**b,
                (LabelValue::Number(a), Value::Number(b)) => a == b,
                (LabelValue::Bool(a), Value::Bool(b)) => a == b,
                _ => false,
            },
            Label::Union(members) => members.iter().any(|m| self.contains(m, value)),
            Label::ArrayOf(element) => match value {
                Value::Array(items) => items.iter().all(|item| self.contains(element, item)),
                _ => false,
            },
            Label::ObjectOf(element) => match value {
                Value::Object(fields) => fields.iter().all(|(_, v)| self.contains(element, v)),
                _ => false,
            },
            Label::Fields(expected) | Label::Open(expected) => {
                let Value::Object(fields) = value else {
                    return false;
                };
                let closed = matches!(label, Label::Fields(_));
                // A field the label does not name fits only an open label, or
                // is the class, which is what a particle is, not a field.
                expected.iter().all(|(name, field_label)| {
                    let given = fields.iter().find(|(key, _)| key == name);
                    self.contains(field_label, given.map_or(&Value::Null, |(_, v)| v))
                }) && (!closed
                    || fields.iter().all(|(key, _)| {
                        key == "_class" || expected.iter().any(|(name, _)| name == key)
                    }))
            }
        }
    }

    /// Where in `value`, which is not in `label`, it goes wrong: the way in
    /// from `field`, and what is there, `code_handler_takes`' words. `None`
    /// when the value itself is what does not fit.
    pub fn fault(&self, field: &str, label: &Label, value: &crate::value::Value) -> Option<String> {
        use crate::value::Value;
        let null = Value::Null;
        let mut path = field.to_string();
        let mut found = None;
        let mut here = (label, value);
        while let Some(inner) = self.inside(here.0, here.1) {
            let value = here.1;
            here = match (inner, value) {
                (Label::ArrayOf(element), Value::Array(items)) => {
                    let at = items.iter().position(|v| !self.contains(element, v))?;
                    path.push_str(&format!("[{at}]"));
                    (element, &items[at])
                }
                (Label::ObjectOf(element), Value::Object(fields)) => {
                    let (key, v) = fields.iter().find(|(_, v)| !self.contains(element, v))?;
                    path.push_str(&format!(".{key}"));
                    (element, v)
                }
                (Label::Fields(expected) | Label::Open(expected), Value::Object(fields)) => {
                    let given = |name: &str| {
                        let field = fields.iter().find(|(key, _)| key == name);
                        field.map_or(&null, |(_, v)| v)
                    };
                    let wrong = expected.iter().find(|(n, l)| !self.contains(l, given(n)));
                    match wrong {
                        Some((name, label)) => {
                            path.push_str(&format!(".{name}"));
                            (label, given(name))
                        }
                        None => {
                            let named = |key: &str| expected.iter().any(|(name, _)| name == key);
                            let (key, _) = fields
                                .iter()
                                .find(|(key, _)| *key != "_class" && !named(key))?;
                            return Some(format!(
                                "'{path}' has a field '{key}', which it does not name"
                            ));
                        }
                    }
                }
                _ => break,
            };
            found = Some(match here.1 {
                Value::Null => format!("'{path}' is missing"),
                other => format!("'{path}' holds a {}", crate::interpreter::type_name(other)),
            });
        }
        found
    }

    /// The part of `label` that says what is inside `value`: the only list,
    /// or object, among what it may be. `None` when none does, or several.
    fn inside<'a>(&'a self, label: &'a Label, value: &crate::value::Value) -> Option<&'a Label> {
        use crate::value::Value;
        match (label, value) {
            (Label::Named(name), _) => self.inside(self.defs.get(name)?, value),
            (Label::Union(members), _) => {
                let mut fit = members.iter().filter_map(|m| self.inside(m, value));
                fit.next().filter(|_| fit.next().is_none())
            }
            (Label::ArrayOf(_), Value::Array(_))
            | (Label::ObjectOf(_) | Label::Fields(_) | Label::Open(_), Value::Object(_)) => {
                Some(label)
            }
            _ => None,
        }
    }
}

fn value_kind(value: &crate::value::Value) -> ValueKind {
    use crate::value::Value;
    match value {
        Value::Number(_) => ValueKind::Number,
        Value::Str(_) => ValueKind::String,
        Value::Bool(_) => ValueKind::Boolean,
        Value::Null => ValueKind::Null,
        Value::Array(_) => ValueKind::Array,
        Value::Object(_) => ValueKind::Object,
    }
}

/// `value is class`.
pub fn is_particle_of(value: &crate::value::Value, class: &str) -> bool {
    use crate::value::Value;
    let Value::Object(fields) = value else {
        return false;
    };
    fields
        .iter()
        .any(|(key, v)| key == "_class" && matches!(v, Value::Str(name) if &**name == class))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    fn program(source: &str) -> Program {
        let lexed = lexer::tokenize(source).expect("tokenize");
        parser::parse(&lexed).expect("parse")
    }

    #[test]
    fn a_union_of_one_type_is_that_type() {
        let p = program(
            "type Color = \"red\" ∪ \"green\"\ntype Fill = String ∪ { stops ∈ Array of Number }\n",
        );
        let types = Types::of(&p);
        assert_eq!(
            types.kind_of(&Label::Named("Color".into())),
            Some(ValueKind::String)
        );
        assert_eq!(types.kind_of(&Label::Named("Fill".into())), None);
        assert_eq!(
            types.kind_of(&Label::Named("Particle".into())),
            Some(ValueKind::Object)
        );
        // No type of that name, so nothing is said of it.
        assert_eq!(types.kind_of(&Label::Named("Point".into())), None);
    }

    #[test]
    fn a_type_may_contain_itself() {
        let p =
            program("type Element = { tag ∈ String, children ∈ Array of (String ∪ Element) }\n");
        let types = Types::of(&p);
        assert_eq!(
            types.kind_of(&Label::Named("Element".into())),
            Some(ValueKind::Object)
        );
    }
}
