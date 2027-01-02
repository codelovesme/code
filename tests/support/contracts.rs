// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The modules' contracts (`crates/modules/<name>/contract.json`) — what
//! `code check` holds a program's emits to — held to the modules.
//!
//! A contract nothing checks is a comment: it says what a module took and
//! answered on the day it was written. So whatever the fixtures send a module
//! is watched (`code trace` records both sides of every emit), and a field,
//! a type or an answer the contract does not have is a failure of the test
//! run. `module_contracts.rs` compares the names with the source as well,
//! for what no fixture can reach.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use code::introspection::HandlerDescription;
use code::module_install::ModuleCapabilities;
use code::types::Types;
use code::value::Value;

pub type Contracts = BTreeMap<String, ModuleCapabilities>;

/// Every first-party module's contract.
pub fn all() -> Contracts {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/modules");
    code::module_install::FIRST_PARTY
        .iter()
        .map(|name| {
            let file = root.join(name).join("contract.json");
            let text = fs::read_to_string(&file).unwrap_or_else(|e| {
                panic!(
                    "{} — every module says what it takes and answers: {e}",
                    file.display()
                )
            });
            let contract = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("{} is not a contract: {e}", file.display()));
            (name.to_string(), contract)
        })
        .collect()
}

pub fn handlers(contract: &ModuleCapabilities) -> &[HandlerDescription] {
    contract.handler_contracts.as_deref().unwrap_or_default()
}

/// What watching one fixture found.
#[derive(Default)]
pub struct Seen {
    /// Where a module and its contract disagree.
    pub wrong: Vec<String>,
    /// `module.Handler` that answered its class, and
    /// `module.Handler.field` for each field of an answer.
    pub answered: BTreeSet<String>,
}

/// Fixtures that send a module what its contract does not have, because that
/// is what they are about.
const DELIBERATE: &[&str] = &[
    // A field no handler reads is ignored, on the borrowed path too.
    "length_borrowed.code",
    // A request without a url fails as any other does.
    "http_client_accepts_what_it_can_render.code",
];

/// Runs the fixture under `code trace` and holds each emit to a module to
/// that module's contract. An `Exception` is every handler's to answer.
pub fn watch(name: &str, path: &Path, contracts: &Contracts, scratch: &Path) -> Seen {
    let mut seen = Seen::default();
    let Ok(program) = code::loader::load(
        &path.to_string_lossy(),
        &code::loader::PolicyResolver(code::loader::LinkPolicy::Any),
    ) else {
        return seen;
    };
    // An alias is one file's own name; two files that disagree about one
    // leave it out.
    let mut linked: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (alias, file) in code::introspection::native_links(&program) {
        let stem = Path::new(&file)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned());
        linked
            .entry(alias)
            .and_modify(|known| {
                if *known != stem {
                    *known = None;
                }
            })
            .or_insert(stem);
    }
    if !linked.values().flatten().any(|m| contracts.contains_key(m)) {
        return seen;
    }
    let out = scratch.join(format!("{name}.trace.json"));
    let _ = fs::remove_file(&out);
    let ran = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("trace")
        .arg("-o")
        .arg(&out)
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .expect("spawn `code trace`");
    // A fixture that is refused leaves none; what it says is another
    // test's.
    let Ok(text) = fs::read_to_string(&out) else {
        if !name.starts_with("fail_") {
            seen.wrong.push(format!(
                "{name}: `code trace` left no trace: {}",
                String::from_utf8_lossy(&ran.stderr)
            ));
        }
        return seen;
    };
    // A value nested thousands deep, or a number past every other, is a
    // fixture's own subject and more than this reader takes. `coverage` says
    // so if a handler is then left unseen.
    let Ok(trace) = serde_json::from_str::<serde_json::Value>(&text) else {
        return seen;
    };
    let types = Types::predefined();
    for event in trace["events"].as_array().into_iter().flatten() {
        let target = event["target"].as_str().unwrap_or_default();
        let module = target.strip_prefix("module:").and_then(|a| linked.get(a));
        let Some(Some(module)) = module else { continue };
        let Some(contract) = contracts.get(module) else {
            continue;
        };
        hold(module, contract, event, &types, name, &mut seen);
    }
    if DELIBERATE.contains(&name) {
        seen.wrong.clear();
    }
    seen
}

fn hold(
    module: &str,
    contract: &ModuleCapabilities,
    event: &serde_json::Value,
    types: &Types,
    fixture: &str,
    seen: &mut Seen,
) {
    let class = event["particle_class"].as_str().unwrap_or_default();
    let (particle, answer) = (&event["particle"], &event["answer"]);
    let Some(handler) = handlers(contract).iter().find(|h| h.name == class) else {
        // What the language says for a module that had nothing to say.
        let silent = format!("'{class}' got no answer from ");
        let said = answer["message"].as_str().unwrap_or_default();
        if !said.starts_with(&silent) && !contract.other_classes {
            seen.wrong.push(format!(
                "{fixture}: module '{module}' answers '{class}', which its contract does not have"
            ));
        }
        return;
    };
    let answers = answer["_class"].as_str().unwrap_or_default();
    let mut wrong = |what: String| {
        seen.wrong
            .push(format!("{fixture}: '{class}' of module '{module}' {what}"))
    };
    // What it was sent was refused: nothing says it was meant to fit. Or what
    // it answered was, by the language, for not being what the contract says.
    if answers == "Exception" {
        let said = answer["message"].as_str().unwrap_or_default();
        let who = format!("'{class}' of module '");
        if said.starts_with(&who) && (said.contains("contract") || said.contains("did not")) {
            wrong(format!("is not as its contract says: {said}"));
        }
        return;
    }
    let mut fits = |side: &str, value: &serde_json::Value, fields: &[_], others: bool| {
        for (name, value) in value.as_object().into_iter().flatten() {
            let field: Option<&code::introspection::FieldDescription> = fields
                .iter()
                .find(|f: &&code::introspection::FieldDescription| f.wire_name == *name);
            let Some(field) = field else {
                if name != "_class" && !others {
                    wrong(format!("{side} '{name}', which its contract does not have"));
                }
                continue;
            };
            let label = field.type_name.as_deref().unwrap_or("Any");
            let label = code::parser::parse_label(label).expect("a label that reads");
            if !types.contains(&label, &to_value(value)) {
                let label = label.spelling();
                wrong(format!(
                    "{side} '{name}' = {value}, and its contract says {label}"
                ));
            }
        }
        for field in fields {
            let label = field.type_name.as_deref().unwrap_or("Any");
            let label = code::parser::parse_label(label).expect("a label that reads");
            let there = value.get(&field.wire_name).is_some();
            if !there && !types.contains(&label, &Value::Null) {
                let (name, label) = (&field.wire_name, label.spelling());
                wrong(format!("{side} no '{name}', and its contract says {label}"));
            }
        }
    };
    fits("took", particle, &handler.fields, handler.other_fields);
    match handler.answers.iter().find(|one| one.name == answers) {
        Some(said) => fits("answered", answer, &said.fields, said.other_fields),
        // Whatever another program answered: the contract has no class for it.
        None if handler.other_answers => {}
        None => {
            wrong(format!(
                "answered {answer}, which its contract does not have"
            ));
            return;
        }
    }
    seen.answered.insert(format!("{module}.{class}"));
    for name in answer
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, _)| name)
    {
        seen.answered.insert(format!("{module}.{class}.{name}"));
    }
}

fn to_value(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(s) => Value::Str(s.as_str().into()),
        serde_json::Value::Array(items) => {
            Value::Array(items.iter().map(to_value).collect::<Vec<_>>().into())
        }
        serde_json::Value::Object(fields) => {
            let fields: Vec<(String, Value)> = fields
                .iter()
                .map(|(name, value)| (name.clone(), to_value(value)))
                .collect();
            Value::Object(std::rc::Rc::new(fields.into()))
        }
    }
}

/// Handlers no fixture gets an answer of the promised class from, and why.
/// `module_contracts.rs` still holds their names to the module's source.
/// One that a fixture does reach has to leave this list.
pub const UNREACHED: &[(&str, &str, &[&str])] = &[
    ("canvas", "works in a page", ALL),
    ("clipboard", "works in a page", ALL),
    ("dom", "works in a page", ALL),
    ("guest", "works in a page", ALL),
    ("indexeddb", "works in a page", ALL),
    ("media", "works in a page", ALL),
    ("router", "works in a page", ALL),
    ("storage", "works in a page", ALL),
    ("telemetry", "works in a page", ALL),
    ("mongodb", "needs a database", ALL),
    ("azure_blob", "needs the service", ALL),
    ("blob_storage", "needs the service", STORED),
    ("cloud_drive", "needs the service", DRIVEN),
    ("api_registry", "needs the registry", &["Warm", "Search"]),
    ("searchxng", "needs the service", &["Search"]),
    ("mailer", "needs a mail server", &["Send"]),
    ("mqtt", "needs a broker", &["Publish"]),
    ("ntfy", "needs the service", &["Notify"]),
    ("oauth", "needs a provider", &["ExchangeCode"]),
    ("localai", "needs a model", MODELLED),
    ("http_client", "needs a server", REQUESTED),
    ("net_client", "needs a server", &["Send"]),
    ("git", "needs a second repository", &["Clone", "Push"]),
    ("tty", "needs a terminal", &["Start", "Draw", "Size"]),
    (
        "window",
        "needs a desktop's clipboard and fonts",
        &["Font", "Copy", "Paste"],
    ),
];

/// Every handler of the module.
pub const ALL: &[&str] = &[];
const STORED: &[&str] = &["Put", "Upload", "Get", "Download", "Delete", "List"];
const DRIVEN: &[&str] = &[
    "ExchangeCode",
    "RefreshToken",
    "GetQuota",
    "ListFiles",
    "UploadFile",
    "DownloadFile",
    "DeleteFile",
];
const MODELLED: &[&str] = &["ChatJson", "Transcribe", "TranscribeWithOptions", "Speak"];
const REQUESTED: &[&str] = &["Delete", "Head", "Options", "Post", "Put", "Patch"];

/// Every handler is answered by a fixture or is in `UNREACHED`, not both.
pub fn coverage(contracts: &Contracts, answered: &BTreeSet<String>) -> Vec<String> {
    let mut wrong = Vec::new();
    for (module, contract) in contracts {
        let excused = UNREACHED.iter().find(|(name, ..)| name == module);
        for handler in handlers(contract) {
            let name = &handler.name;
            let excused = excused
                .is_some_and(|(_, _, which)| which.is_empty() || which.contains(&name.as_str()));
            match (answered.contains(&format!("{module}.{name}")), excused) {
                (false, false) => wrong.push(format!(
                    "no fixture gets an answer from '{name}' of module '{module}': its contract \
                     is held to nothing (add one to tests/module_answers.code, or say why not in \
                     tests/support/contracts.rs)"
                )),
                (true, true) => wrong.push(format!(
                    "a fixture reaches '{name}' of module '{module}': take it out of UNREACHED \
                     in tests/support/contracts.rs"
                )),
                _ => {}
            }
        }
    }
    wrong
}
