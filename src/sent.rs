// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What the language itself sends a program's handlers, for the labels
//! `code check --write-types` writes: no `send` in the program shows it.

use crate::ast::{Label, LabelValue};

/// The type of `field` of a `class` the language makes, where it has one: `Any`
/// for a field an `Exception` may have besides its own.
pub(crate) fn field(class: &str, field: &str) -> Option<Label> {
    if field == "_class" {
        return Some(named("String"));
    }
    let label = match (class, field) {
        ("Exception", _) => {
            let Label::Open(fields) = crate::failures::exception() else {
                unreachable!("an open label");
            };
            let known = fields.into_iter().find(|(name, _)| name == field);
            return Some(known.map_or(named("Any"), |(_, label)| label));
        }
        ("Trace", "root") => Label::Open(vec![
            ("from".to_string(), named("String")),
            ("class".to_string(), named("String")),
            ("particle".to_string(), named("Any")),
            ("program".to_string(), named("String").or_null()),
        ]),
        ("Trace", "started" | "ms" | "dropped") => named("Number"),
        ("Trace", "ok") => named("Boolean"),
        ("Trace", "steps") => {
            let failure = Label::Open(vec![
                ("message".to_string(), named("String")),
                ("at".to_string(), named("String").or_null()),
            ]);
            Label::ArrayOf(Box::new(Label::Open(vec![
                ("id".to_string(), named("Number")),
                ("parent".to_string(), named("Number").or_null()),
                ("target".to_string(), named("String")),
                ("class".to_string(), named("String")),
                ("at".to_string(), named("Number")),
                ("ms".to_string(), named("Number")),
                ("ok".to_string(), named("Boolean")),
                ("failure".to_string(), failure.or_null()),
                ("program".to_string(), named("String").or_null()),
            ])))
        }
        ("Offer" | "Module", "app" | "name") => named("String"),
        ("Module", "particle") => named("Particle"),
        _ => return None,
    };
    Some(label)
}

/// What `core` answers to a `class`.
pub(crate) fn answered(class: &str) -> Option<Label> {
    let value = match class {
        "Linked" => named("Boolean"),
        "Timestamp" | "TimezoneOffset" => named("Number"),
        _ => return None,
    };
    let class = Label::Value(LabelValue::Str(format!("{class}Result")));
    let fields = [("_class", class), ("value", value)];
    let fields = fields.map(|(name, label)| (name.to_string(), label));
    Some(Label::Fields(fields.into()))
}

fn named(name: &str) -> Label {
    Label::Named(name.to_string())
}
