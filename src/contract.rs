// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The contract of a module written in Code. A program that links a module is
//! held to what the module says it takes and answers, so `code build --target
//! shared` and `--target static` write that down beside the library, as the
//! manifest a release of any other module comes with.

use std::path::{Path, PathBuf};

use crate::ast::{EmitTarget, Label, LabelValue, NativeFormat, Program, Stmt};
use crate::diagnostics::contracts_of;
use crate::entry::{answered, class_sent, spelled, union};
use crate::introspection::{
    described, AnswerDescription, Comments, FieldDescription, HandlerDescription, LinkDescription,
};
use crate::module_install::{Manifest, CAPABILITIES_SCHEMA_VERSION};
use crate::types::{answer_name, Types, FAILURE, UNSAID};

/// Where the manifest of the module `library` goes, and its text.
pub(crate) fn manifest(
    program: &Program,
    library: &Path,
    shared: bool,
) -> Result<(PathBuf, String), String> {
    let path = library.with_extension("json");
    // Another build's is written over; a file of the person's own is not.
    if path.exists() && Manifest::read(&path).is_err() {
        return Err(format!(
            "the module's manifest goes to '{}', and what is there is something else — build it \
             under another name (`-o`)",
            path.display()
        ));
    }
    let name = library.file_stem().unwrap_or_default().to_string_lossy();
    let handlers = handlers(program);
    let names: Vec<&str> = handlers.iter().map(|h| h.name.as_str()).collect();
    let mut manifest = serde_json::json!({
        "name": name,
        "version": "0.0.0",
        "abi_version": crate::codegen::MODULE_ABI_VERSION,
        "handlers": names,
        "platforms": {},
        "capabilities": {
            "schema_version": CAPABILITIES_SCHEMA_VERSION,
            "handler_contracts": handlers,
        },
    });
    let program = crate::links::settled(program);
    let (emits, links) = base_and_links(&program);
    if !emits.is_empty() {
        manifest["capabilities"]["emits"] = serde_json::json!(emits);
    }
    if shared {
        manifest["capabilities"]["links"] = serde_json::json!(links);
    }
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    Ok((path, text + "\n"))
}

/// Each `.code` file the program's own file links, but for a `link new`, by
/// its name there, and what its handlers take and answer.
pub(crate) fn of_linked_files(program: &Program) -> Vec<(String, Vec<HandlerDescription>)> {
    fn numbered(statements: &[Stmt], number: usize) -> Option<&[Stmt]> {
        statements.iter().find_map(|statement| match statement {
            Stmt::Import { body, file, .. } if *file == number => Some(&body.statements[..]),
            Stmt::Import { body, .. } => numbered(&body.statements, number),
            _ => None,
        })
    }
    let types = answered(
        program,
        &Types::of(program),
        Some(&contracts_of(program)),
        Some(&Default::default()),
    );
    let linked = program
        .statements
        .iter()
        .filter_map(|statement| match statement {
            Stmt::Import {
                alias: Some(alias),
                new: false,
                file,
                ..
            } => Some((alias, *file)),
            Stmt::Link {
                alias: Some(alias),
                new: false,
                opened: Some(file),
                ..
            } => Some((alias, *file)),
            _ => None,
        });
    let described = linked.map(|(alias, number)| {
        let mut found = Vec::new();
        for statement in numbered(&program.statements, number).unwrap_or_default() {
            if matches!(statement, Stmt::HandlerDef { .. }) {
                let statement = std::slice::from_ref(statement);
                each(statement, &Comments::default(), &types, &mut found);
            }
        }
        (alias.clone(), found)
    });
    described.collect()
}

/// The classes the program's own file emits to its base, and its links, but
/// for each `link new`, with what it sends there.
fn base_and_links(program: &Program) -> (Vec<String>, Vec<LinkDescription>) {
    let mut links = Vec::new();
    for statement in &program.statements {
        let name = match statement {
            Stmt::Import {
                alias: Some(alias),
                new: false,
                ..
            }
            | Stmt::Link {
                alias: Some(alias),
                new: false,
                ..
            }
            | Stmt::ImportNative {
                alias,
                new: false,
                format: NativeFormat::Dynamic,
                ..
            } => alias,
            _ => continue,
        };
        links.push(LinkDescription {
            name: crate::links::written(name).to_string(),
            sends: Vec::new(),
        });
    }
    let mut emits = Vec::new();
    sent(&program.statements, &mut emits, &mut links);
    emits.sort();
    emits.dedup();
    for link in &mut links {
        link.sends.sort();
        link.sends.dedup();
    }
    (emits, links)
}

fn sent(statements: &[Stmt], emits: &mut Vec<String>, links: &mut [LinkDescription]) {
    for statement in statements {
        match statement {
            Stmt::Send {
                particle, target, ..
            }
            | Stmt::Emit {
                particle,
                target: Some(target),
                ..
            } => {
                let Some(class) = class_sent(particle) else {
                    continue;
                };
                let to = match target {
                    EmitTarget::Base => {
                        emits.push(class.to_string());
                        continue;
                    }
                    EmitTarget::File(to) => to.to.as_str(),
                    EmitTarget::Module(alias) => crate::links::written(alias),
                    _ => continue,
                };
                if let Some(link) = links.iter_mut().find(|link| link.name == to) {
                    link.sends.push(class.to_string());
                }
            }
            Stmt::If { body, .. }
            | Stmt::Loop { body, .. }
            | Stmt::OnFailure { body, .. }
            | Stmt::HandlerDef { body, .. } => sent(body, emits, links),
            _ => {}
        }
    }
}

/// What each of the program's handlers takes and answers. `Exception` and
/// `Trace` are the language's to send, not a base's.
fn handlers(program: &Program) -> Vec<HandlerDescription> {
    let types = answered(
        program,
        &Types::of(program),
        Some(&contracts_of(program)),
        // By here the check has passed: a name is what its label says, also
        // where it is given what may be anything.
        Some(&Default::default()),
    );
    let mut found = Vec::new();
    let comments = Comments::of(&program.starts, program.origin.as_ref());
    each(&program.statements, &comments, &types, &mut found);
    found
}

fn each(
    statements: &[Stmt],
    comments: &Comments,
    types: &Types,
    found: &mut Vec<HandlerDescription>,
) {
    for (at, statement) in statements.iter().enumerate() {
        if let Stmt::Import { body, origin, .. } = statement {
            each(body, &Comments::of_linked(body, origin), types, found);
        }
        let (Stmt::HandlerDef { fields, .. }, Some(mut handler)) =
            (statement, described(statement, comments.above(at)))
        else {
            continue;
        };
        if matches!(handler.name.as_str(), "Exception" | "Trace") {
            continue;
        }
        for (told, field) in handler.fields.iter_mut().zip(fields) {
            told.binding_name = None;
            told.type_name = field.annotation.as_ref().map(|label| spelled(label, types));
        }
        (handler.answers, handler.other_answers) = answers(&handler.name, types);
        found.push(handler);
    }
}

type Fields = Vec<(String, Label)>;

/// The classes the handler for `class` answers, and whether it may answer
/// others. A class answered in several shapes has the fields of each: one that
/// some of them lack takes null.
fn answers(class: &str, types: &Types) -> (Vec<AnswerDescription>, bool) {
    let mut found: Vec<(String, Fields, bool)> = Vec::new();
    let mut others = false;
    let label = types.get(&answer_name(None, class));
    for member in label.into_iter().flat_map(|label| types.members(label)) {
        let (Label::Fields(fields) | Label::Open(fields)) = member else {
            others |= !matches!(member, Label::Named(name) if name == FAILURE);
            continue;
        };
        let class = fields.iter().find_map(|(name, label)| match label {
            Label::Value(LabelValue::Str(class)) if name == "_class" => Some(class),
            _ => None,
        });
        let Some(class) = class else {
            others = true;
            continue;
        };
        if class == "Exception" {
            continue;
        }
        let open = matches!(member, Label::Open(_));
        let given = fields
            .iter()
            .filter(|(name, _)| name != "_class" && name != UNSAID);
        let given: Fields = given.cloned().collect();
        let Some((_, all, was_open)) = found.iter_mut().find(|(one, ..)| one == class) else {
            found.push((class.clone(), given, open));
            continue;
        };
        *was_open |= open;
        let null = || Label::Named("Null".to_string());
        for (name, label) in all.iter_mut() {
            let also = given.iter().find(|(one, _)| one == name);
            let also = also.map_or_else(null, |(_, label)| label.clone());
            *label = union(vec![label.clone(), also]);
        }
        for (name, label) in given {
            if !all.iter().any(|(one, _)| *one == name) {
                all.push((name, union(vec![label, null()])));
            }
        }
    }
    // One that only ever fails says nothing of what it answers.
    others |= found.is_empty();
    let told = found.into_iter().map(|(name, fields, other_fields)| {
        let fields = fields
            .into_iter()
            .map(|(wire_name, label)| FieldDescription {
                wire_name,
                binding_name: None,
                type_name: Some(spelled(&label, types)),
            });
        AnswerDescription {
            name,
            fields: fields.collect(),
            other_fields,
        }
    });
    (told.collect(), others)
}
