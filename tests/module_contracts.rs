// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Each first-party module's contract against its source: the names in one
//! are the names in the other. What the modules really take and answer is
//! watched while the fixtures run (`support/contracts.rs`); this is for the
//! handlers that need a page, a database or a network to answer at all.
#![cfg(feature = "install")]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[path = "support/contracts.rs"]
mod contracts;
#[path = "support/modules.rs"]
mod modules;

/// The module's own files: its Rust, and the page's half when it has one.
/// Comments are left out — a name only a comment has is not in the module.
fn source(module: &str) -> String {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/modules")
        .join(module);
    let mut files: Vec<_> = fs::read_dir(crate_dir.join("src"))
        .expect("a module has a src/")
        .map(|entry| entry.unwrap().path())
        .collect();
    files.push(crate_dir.join("page.mjs"));
    let mut text = String::new();
    for file in files.iter().filter(|file| file.is_file()) {
        for line in fs::read_to_string(file).unwrap().lines() {
            if !line.trim_start().starts_with("//") {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    text
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `name` as a whole word somewhere in `text`.
fn has(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        !text[..at].ends_with(is_name) && !text[at + name.len()..].starts_with(is_name)
    })
}

#[test]
fn a_contract_reads_and_names_each_handler_once() {
    for (module, contract) in contracts::all() {
        let mut names = BTreeSet::new();
        contract
            .validate()
            .unwrap_or_else(|e| panic!("{module}: {e}"));
        assert!(!contracts::handlers(&contract).is_empty(), "{module}");
        for handler in contracts::handlers(&contract) {
            let name = &handler.name;
            assert!(names.insert(name.clone()), "{module}: {name} twice");
            let answer = handler.answers.iter().flat_map(|answer| &answer.fields);
            for field in handler.fields.iter().chain(answer) {
                let label = field
                    .type_name
                    .as_deref()
                    .unwrap_or_else(|| panic!("{module}: {name}.{} has no type", field.wire_name));
                if let Err(e) = code::parser::parse_label(label) {
                    panic!("{module}: {name}.{} ∈ {label}: {e}", field.wire_name);
                }
            }
        }
    }
}

/// Everything a contract names is in the module. A test double also takes
/// what the module it stands in for does, and ignores it.
#[test]
fn what_a_contract_names_is_in_the_module() {
    let mut wrong = Vec::new();
    for (module, contract) in contracts::all() {
        let mut text = source(&module);
        if let Some(real) = module.strip_suffix("_mock") {
            text.push_str(&source(real));
        }
        for handler in contracts::handlers(&contract) {
            let classes = handler.answers.iter().map(|answer| answer.name.as_str());
            let answer = handler.answers.iter().flat_map(|answer| &answer.fields);
            let fields = handler.fields.iter().chain(answer);
            for name in std::iter::once(handler.name.as_str())
                .chain(classes)
                .chain(fields.map(|field| field.wire_name.as_str()))
            {
                if !has(&text, name) {
                    wrong.push(format!("{module}: {}: '{name}'", handler.name));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "in the contract and not in the module:\n{}",
        wrong.join("\n")
    );
}

/// Every field the module reads off the particle it was sent is in its
/// contract: one left out would make a correct program an error.
#[test]
fn what_a_module_reads_is_in_its_contract() {
    let mut wrong = Vec::new();
    for (module, contract) in contracts::all() {
        let handlers = contracts::handlers(&contract);
        let known: BTreeSet<&str> = handlers
            .iter()
            .flat_map(|handler| &handler.fields)
            .map(|field| field.wire_name.as_str())
            .chain(["_class"])
            .collect();
        let text = source(&module);
        for name in fields_read(&text) {
            if !known.contains(name) {
                wrong.push(format!("{module}: '{name}'"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "read by the module and not in its contract:\n{}",
        wrong.join("\n")
    );
}

/// The names a module's source reads off its particle: what follows it in a
/// call (`find_field(particle, "name")`, `text(particle, class, "name")`), and
/// the list of a loop that reads one after another.
fn fields_read(text: &str) -> BTreeSet<&str> {
    let mut found = BTreeSet::new();
    let given = ["(particle,", "(p,"].map(|given| text.match_indices(given));
    for (at, matched) in given.into_iter().flatten() {
        let mut rest = text[at + matched.len()..].trim_start();
        if let Some(after) = rest.strip_prefix("class,") {
            rest = after.trim_start();
        }
        found.extend(rest.strip_prefix('"').and_then(|r| r.split('"').next()));
    }
    for (at, matched) in text.match_indices("for name in [") {
        let rest = &text[at + matched.len()..];
        let list = &rest[..rest.find(']').unwrap_or(0)];
        let body = &rest[list.len()..rest.len().min(list.len() + 200)];
        if body.contains("(particle, name") {
            found.extend(list.split('"').skip(1).step_by(2));
        }
    }
    // A capital is a class: the handler's own name, for its errors.
    found.retain(|name| !name.starts_with(|c: char| c.is_ascii_uppercase()));
    found
}

/// Each `code` example of a module's README, checked against the contracts. A
/// piece of a program may name what the page does not show, and a piece that is
/// one value is no program.
#[test]
fn what_a_readme_shows_is_what_the_module_takes_and_answers() {
    let dir = std::env::temp_dir().join(format!("code-readmes-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/modules");
    let names: Vec<String> = contracts::all().into_keys().collect();
    for name in &names {
        // The check reads what is beside a library, and not the library.
        fs::write(dir.join(format!("{name}.so")), "").unwrap();
        fs::write(
            dir.join(format!("{name}.json")),
            modules::manifest(name).unwrap(),
        )
        .unwrap();
    }
    let mut wrong = Vec::new();
    for name in &names {
        let page = fs::read_to_string(crates.join(name).join("README.md")).unwrap_or_default();
        for example in page.split("```code\n").skip(1) {
            let text = example.split("\n```").next().unwrap();
            if text.starts_with('{') {
                continue;
            }
            fs::write(dir.join("main.code"), text.replace(".a\"", ".so\"")).unwrap();
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_code"))
                .current_dir(&dir)
                .args(["check", "main.code"])
                .output()
                .unwrap();
            let said: serde_json::Value = serde_json::from_slice(&out.stdout)
                .unwrap_or_else(|_| panic!("{name}: {}", String::from_utf8_lossy(&out.stderr)));
            for found in said["diagnostics"].as_array().unwrap() {
                let elsewhere = ["undefined-variable", "unknown-target"];
                let code = found["code"].as_str().unwrap();
                let own = code == "unknown-handler" && found["target"] == "this";
                if found["severity"] == "error" && !own && !elsewhere.contains(&code) {
                    wrong.push(format!("{name}: {}\n{text}\n", found["message"]));
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
