// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Data types as sets of values.
//!
//! A label (`ast::Label`) names a set of values: one of the six types, `Any`,
//! an object with these fields, a list of these, one of several (`∪`), or
//! just one value (`"red"`). `type Name = <label>` gives one a name, so a
//! label can say `Color`, and a type can contain itself (`Element`'s
//! children are elements). `Particle` is predefined: the objects with a
//! `_class` field. So is `Exception`, what every failure is. A name the
//! file declares no `type` for is the class of that name: `Greeting` is `{ _class ∈ "Greeting", … }`.
//!
//! A `type` is its file's own. The parser settles that as it reads a file
//! (`parser::parse_file`), so here every name is one type's.

use std::collections::{HashMap, HashSet};

use crate::ast::{Label, LabelValue, Program, Stmt, ValueKind};

/// Whether `name` is a type of the language's own.
pub fn is_predefined(name: &str) -> bool {
    matches!(name, "Any" | "Null" | "Particle" | "Exception") || ValueKind::parse(name).is_some()
}

/// Every `type` the program declares, by name, with the predefined ones.
#[derive(Debug, Clone, Default)]
pub struct Types {
    defs: HashMap<String, Label>,
    /// The path of the module each alias names, where the whole program means
    /// one by it. Only where what modules answer is followed.
    modules: HashMap<String, String>,
}

/// What an emit answers besides a particle its handler returns. Each is a
/// name no program can write, for null or an Exception, so that one is told
/// from a null or an Exception somebody meant.
///
/// It failed: `core`'s Exception.
pub(crate) const FAILURE: &str = "a failure";
/// A place past the end of a list, or a field of a failure.
pub(crate) const ABSENT: &str = "nothing there";
/// Null as well, and meant: one of a handler's answers has the field and
/// another has not. Told from a field that is there and holds null.
pub(crate) const LEFT_OUT: &str = "left out";
/// A field of a particle whose others nobody has said anything about: what a
/// module answers without naming its fields, or a class asked about of a value
/// the check cannot follow. Nothing is told of one read from it.
pub(crate) const UNSAID: &str = "the rest unsaid";

/// The name of the type of what a handler answers, this program's own or that
/// of the module at `path`. A handler may answer with its own answer inside,
/// so its type is spoken of by name.
pub(crate) fn answer_name(path: Option<&str>, class: &str) -> String {
    match path {
        None => format!("what '{class}' answers"),
        Some(path) => format!("what '{class}' of '{path}' answers"),
    }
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
        defs.insert("Exception".to_string(), crate::failures::exception());
        Types {
            defs,
            modules: HashMap::new(),
        }
    }

    /// These, and names for what an emit may answer.
    pub(crate) fn with_answers(&self) -> Types {
        let mut types = self.clone();
        types.define(ABSENT, Label::Named("Null".to_string()));
        types.define(LEFT_OUT, Label::Named("Null".to_string()));
        types.define(FAILURE, crate::failures::exception());
        types
    }

    pub(crate) fn define(&mut self, name: &str, label: Label) {
        self.defs.insert(name.to_string(), label);
    }

    pub(crate) fn undefine(&mut self, name: &str) {
        self.defs.remove(name);
    }

    /// `alias` is the module at `path`, for the files that do not link it
    /// themselves.
    pub(crate) fn module(&mut self, alias: &str, path: &str) {
        self.modules.insert(alias.to_string(), path.to_string());
    }

    pub(crate) fn module_path(&self, alias: &str) -> Option<&str> {
        self.modules.get(alias).map(String::as_str)
    }

    /// Everything a value in `label` can be, each by itself, with the names
    /// of `ABSENT` and `FAILURE` left as they are.
    pub(crate) fn members<'a>(&'a self, label: &'a Label) -> Vec<&'a Label> {
        fn into<'a>(
            types: &'a Types,
            label: &'a Label,
            seen: &mut Vec<&'a str>,
            found: &mut Vec<&'a Label>,
        ) {
            match label {
                Label::Union(members) => {
                    members.iter().for_each(|m| into(types, m, seen, found));
                }
                Label::Named(name) if !matches!(name.as_str(), ABSENT | FAILURE) => {
                    match types.defs.get(name) {
                        Some(def) if !seen.contains(&name.as_str()) => {
                            seen.push(name);
                            into(types, def, seen, found);
                        }
                        Some(_) => {}
                        None => found.push(label),
                    }
                }
                one => found.push(one),
            }
        }
        let mut found = Vec::new();
        into(self, label, &mut Vec::new(), &mut found);
        found
    }

    /// `label` as a message says it: a particle by its class, what a handler
    /// answers by what that is, and what nobody meant left out.
    pub(crate) fn told(&self, label: &Label) -> String {
        self.told_within(label, 0)
    }

    fn told_within(&self, label: &Label, depth: usize) -> String {
        let mut said: Vec<String> = Vec::new();
        let members = self.members(label);
        for member in members.iter().filter(|one| !crate::entry::unmeant(one)) {
            let one = match member {
                one if !crate::lacks::classes_of(one).is_empty() => {
                    crate::lacks::classes_of(one).join(" ∪ ")
                }
                Label::ArrayOf(of) => match self.told_within(of, depth + 1) {
                    of if of.is_empty() || depth > 1 => "Array".to_string(),
                    of if of.contains(" ∪ ") => format!("Array of ({of})"),
                    of => format!("Array of {of}"),
                },
                Label::Fields(fields) | Label::Open(fields)
                    if fields.len() > 3 || depth > 1 && !fields.is_empty() =>
                {
                    let s = if fields.len() == 1 { "" } else { "s" };
                    format!("{{ {} field{s} }}", fields.len())
                }
                Label::Fields(fields) | Label::Open(fields) if !fields.is_empty() => {
                    let field = |(name, label): &(String, Label)| match self
                        .told_within(label, depth + 1)
                    {
                        of if of.is_empty() => name.clone(),
                        of => format!("{name} ∈ {of}"),
                    };
                    let mut fields: Vec<String> = fields.iter().map(field).collect();
                    if matches!(member, Label::Open(_)) {
                        fields.push("…".to_string());
                    }
                    format!("{{ {} }}", fields.join(", "))
                }
                one => one.spelling(),
            };
            if !said.contains(&one) {
                said.push(one);
            }
        }
        said.sort_by_key(|one| one == "Null");
        said.join(" ∪ ")
    }

    /// Whether some value may be in both: `false` only where none is.
    pub(crate) fn meet(&self, a: &Label, b: &Label) -> bool {
        self.meet_within(a, b, 0)
    }

    fn meet_within(&self, a: &Label, b: &Label, depth: usize) -> bool {
        if depth > 12 {
            return true;
        }
        let bs = self.members(b);
        self.members(a)
            .into_iter()
            .any(|a| bs.iter().any(|b| self.one_meets(a, b, depth)))
    }

    fn one_meets(&self, a: &Label, b: &Label, depth: usize) -> bool {
        let (a, b) = (self.resolve(a), self.resolve(b));
        let (Some(of_a), Some(of_b)) = (self.kind_of(a), self.kind_of(b)) else {
            return true;
        };
        if of_a != of_b {
            return false;
        }
        match (a, b) {
            (Label::Value(x), Label::Value(y)) => x == y,
            (Label::Fields(x) | Label::Open(x), Label::Fields(y) | Label::Open(y)) => {
                let holds = |one: &Label, of: &[(String, Label)], other: &[(String, Label)]| {
                    of.iter().all(|(name, label)| {
                        match other.iter().find(|(field, _)| field == name) {
                            Some((_, theirs)) => self.meet_within(label, theirs, depth + 1),
                            // A label says nothing of a class it does not name.
                            None => {
                                name == "_class"
                                    || matches!(one, Label::Open(_))
                                    || self.admits_null(label)
                            }
                        }
                    })
                };
                holds(b, x, y) && holds(a, y, x)
            }
            (Label::ObjectOf(x), Label::Fields(fields) | Label::Open(fields))
            | (Label::Fields(fields) | Label::Open(fields), Label::ObjectOf(x)) => fields
                .iter()
                .all(|(_, label)| self.meet_within(label, x, depth + 1)),
            // Two lists may both be empty.
            _ => true,
        }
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
            let message = if is_predefined(name) {
                format!("type '{name}' is the language's own — use another name")
            } else {
                format!(
                    "type '{name}' is defined twice in one file — one of them needs another name"
                )
            };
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
