// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code check` on what a program sends a linked module (`check_with` in
//! `src/diagnostics.rs`), against the contract in the module's manifest.
//! Nothing here is run: a module is a marker file and its real contract.
#![cfg(feature = "install")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("code-emits-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A module beside the program, with the manifest a release writes.
    fn module(&self, name: &str) {
        self.write(&format!("{name}.so"), "not a real library");
        let manifest = format!(
            r#"{{"name": "{name}", "version": "1.0.0", "abi_version": 2, "handlers": [],
                "vars": [], "capabilities": {}, "platforms": {{}}}}"#,
            contract(name)
        );
        self.write(&format!("{name}.json"), &manifest);
    }

    /// `code check`: whether it passed, and each diagnostic.
    fn check(&self) -> (bool, Vec<serde_json::Value>) {
        let out = Command::new(env!("CARGO_BIN_EXE_code"))
            .current_dir(&self.0)
            .args(["check", "main.code"])
            .output()
            .unwrap();
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let found = report["diagnostics"].as_array().unwrap().clone();
        (out.status.success(), found)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn contract(name: &str) -> String {
    let file = format!("crates/modules/{name}/contract.json");
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap()
}

/// `(code, line, field, suggestion)`, the parts a tool would act on.
fn parts(found: &[serde_json::Value]) -> Vec<(&str, u64, Option<&str>, Option<&str>)> {
    found
        .iter()
        .map(|d| {
            (
                d["code"].as_str().unwrap(),
                d["location"]["line"].as_u64().unwrap_or(0),
                d["field"].as_str(),
                d["suggestion"].as_str(),
            )
        })
        .collect()
}

#[test]
fn a_wrong_name_or_type_sent_to_a_module_is_reported() {
    let dir = Dir::new("wrong");
    for module in ["console", "json", "strings"] {
        dir.module(module);
    }
    dir.write(
        "main.code",
        r#"link "console" as term
link "json" as json
link "strings" as strings
send Contains { value = "hello", saerch = "h" } to strings
send Pritn { value = "hello" } to term
send Parse { value = "[1]" } to json
send Split { value = "a,b", separator = "," } to strings get { valeu }
send Join { value = ["a", 2], separator = "," } to strings
Said { text ∈ String } =>
    send Trim { valu = text } to strings
    send Trim { value = text, extra = 1 } to strings
    return Done
"#,
    );
    let (passed, found) = dir.check();
    assert!(!passed);
    assert_eq!(
        parts(&found),
        [
            ("missing-field", 4, Some("search"), Some("search")),
            ("unknown-handler", 5, None, Some("Print")),
            ("unknown-field", 6, Some("value"), None),
            ("missing-field", 6, Some("text"), None),
            ("unknown-field", 7, Some("valeu"), Some("value")),
            ("type-mismatch", 8, Some("value"), None),
            ("missing-field", 10, Some("value"), Some("value")),
            ("unknown-field", 11, Some("extra"), None),
        ]
    );
    assert_eq!(found[0]["target"], "strings");
    // The field that is wrong, not all of the emit.
    let place = |d: &serde_json::Value| {
        let at = &d["location"];
        (at["column"].as_u64(), at["end_column"].as_u64())
    };
    assert_eq!(place(&found[5]), (Some(13), Some(29)));
    assert_eq!(
        found[0]["message"],
        "'Contains' of module 'strings' takes 'search' ∈ String, and this send does not give it \
         — the send gives 'saerch': is that the one meant?"
    );
    // Nothing given is like it, and the module's label is not to be widened.
    assert_eq!(
        found[3]["message"],
        "'Parse' of module 'json' takes 'text' ∈ String, and this send does not give it"
    );
}

/// `code run` asks the same first, so the module — here not even a library —
/// is never reached; `code build` asks through the same function.
#[test]
fn a_run_refuses_it_too() {
    let dir = Dir::new("run");
    dir.module("console");
    dir.write(
        "main.code",
        "link \"console\" as term\nsend Pritn to term\n",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .current_dir(&dir.0)
        .args(["run", "main.code"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        said.contains("module 'console' has no handler named 'Pritn' (try 'Print')"),
        "{said}"
    );
}

/// Built in one statement and sent in another, it is still known.
#[test]
fn what_was_built_elsewhere_in_the_file_is_reported_too() {
    let dir = Dir::new("elsewhere");
    dir.module("strings");
    dir.write(
        "main.code",
        r#"link "strings" as strings
asked = Contains { value = "hello" }
send asked to strings
"#,
    );
    let (passed, found) = dir.check();
    assert!(!passed);
    assert_eq!(parts(&found), [("missing-field", 3, Some("search"), None)]);
    assert_eq!(
        found[0]["message"],
        "'Contains' of module 'strings' takes 'search' ∈ String, and 'asked' does not give it"
    );
}

/// What is right, and what cannot be known from the source, is left alone.
#[test]
fn nothing_is_said_of_what_fits_or_is_not_known() {
    let dir = Dir::new("right");
    for module in ["console", "strings", "membrane", "net_client"] {
        dir.module(module);
    }
    dir.write(
        "main.code",
        r#"link "console" as term
link "strings" as strings
link "membrane" as host
link "net_client" as far
| A field left out, or null, is a field left out.
send Print { value = null } to term
send Slice { value = "text" } to strings get { value, message }
| Built elsewhere: its class is not in this statement.
said = { _class = "Pritn" }
send said to term
| Carried on to whoever is behind the module.
send Anything { at_all = 1 } to host get { whatever }
| The other side's answer.
send Send { particle = { _class = "Ask" } } to far get { anything }
"#,
    );
    assert_eq!(dir.check(), (true, vec![]));
}

/// A module that does not say what it takes and answers is not linked, sent
/// something or not.
#[test]
fn a_module_with_no_contract_is_an_error() {
    let dir = Dir::new("unknown");
    dir.write("mine.so", "not a real library");
    dir.write("other.so", "not a real library");
    dir.write(
        "main.code",
        "link \"mine\" as mine\nlink \"other\" as other\nsend Go to mine\nsend Go to mine\n",
    );
    // One made for an earlier Code says so in a form that is not read.
    dir.write(
        "other.json",
        r#"{"name": "other", "version": "1.0.0", "abi_version": 2, "platforms": {},
            "capabilities": {"schema_version": 1, "handler_contracts": []}}"#,
    );
    let (passed, found) = dir.check();
    assert!(!passed);
    assert_eq!(
        parts(&found),
        [
            ("no-contract", 1, None, None),
            ("no-contract", 2, None, None)
        ]
    );
    let message = |at: usize| found[at]["message"].as_str().unwrap();
    assert!(message(0).contains("'mine'"), "{}", message(0));
    assert!(message(0).contains("'mine.json'"), "{}", message(0));
    assert!(
        message(1).contains("written for another version of Code"),
        "{}",
        message(1)
    );
}

/// A program links its modules once, and every file of it emits to them.
#[test]
fn an_emit_in_a_linked_file_is_held_to_the_contract_too() {
    let dir = Dir::new("linked-file");
    dir.module("strings");
    dir.write(
        "main.code",
        "link \"part.code\" as part\n\nsend Go to part\n",
    );
    dir.write(
        "part.code",
        "link \"./strings.so\" as strings\nGo =>\n    send Trim { value = \"x\", side = 1 } to strings\n    \
         send Nope to strings\n    return Done\n",
    );
    let (passed, found) = dir.check();
    assert!(!passed);
    let told = |at: usize| {
        (
            found[at]["code"].as_str(),
            found[at]["location"]["line"].as_u64(),
        )
    };
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(told(0), (Some("unknown-field"), Some(3)));
    assert_eq!(told(1), (Some("unknown-handler"), Some(4)));
}

/// What a place expects is told apart from the sentence, for a tool to write.
#[test]
fn an_unasked_place_says_what_it_expects() {
    let dir = Dir::new("expects");
    dir.write(
        "main.code",
        "type Size = { width ∈ Number }\n\nTake { size ∈ Size } =>\n    return Taken\n\n\
         Go { it ∈ Any } =>\n    send Take { size = it } to this\n    return Done\n",
    );
    let (_, found) = dir.check();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["code"], "unasked-any");
    assert_eq!(found[0]["field"], "it");
    assert_eq!(found[0]["expected"], "{ width ∈ Number }");
}

/// Two files may each have a type of one name, and `--write-types` writes in
/// each what its own holds.
#[test]
fn a_type_named_as_another_file_s_is_written_too() {
    let dir = Dir::new("same-name");
    dir.write(
        "main.code",
        "link \"b.code\" as b\n\nsend Go { job = { made = 1 } } to b\n",
    );
    dir.write(
        "a.code",
        "type Job = { made ∈ Number, … }\n\nSave { job ∈ Job } =>\n    return Saved\n",
    );
    dir.write(
        "b.code",
        "link \"a.code\" as a\ntype Job = { made ∈ Any, … }\n\nGo { job ∈ Job } =>\n    \
         send Save { job = job } to a\n    return Done\n",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .current_dir(&dir.0)
        .args(["check", "main.code", "--write-types"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let written = fs::read_to_string(dir.0.join("b.code")).unwrap();
    let first = "type Job = { made ∈ Number, … }";
    assert!(written.contains(first), "{written}");
    assert_eq!(dir.check(), (true, vec![]));
}
