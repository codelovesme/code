// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What a module answers is held to its contract as it comes, in both
//! backends; a module without a contract is not linked; and `code build`
//! writes the contract of a module written in Code.
#![cfg(all(feature = "llvm", feature = "install"))]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("code-answers-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn write(&self, file: &str, text: &str) {
        fs::write(self.0.join(file), text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }

    fn code(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_code"))
            .current_dir(&self.0)
            .env_remove("CODE_RUN")
            // An `assert` counts.
            .env("CODE_TEST", "1")
            .args(args)
            .output()
            .unwrap()
    }

    /// `lib.code` as `lib.so`, and the manifest written beside it.
    fn library(&self, source: &str) -> serde_json::Value {
        self.write("lib.code", source);
        let out = self.code(&["build", "lib.code", "--target", "shared", "-o", "lib.so"]);
        assert!(out.status.success(), "{}", said(&out));
        serde_json::from_str(&self.read("lib.json")).unwrap()
    }

    /// `main.code` runs through in both backends.
    fn runs(&self, source: &str) {
        self.write("main.code", source);
        for how in [&["run"][..], &["run", "--interpret"]] {
            let out = self.code(&[how, &["--no-check", "main.code"]].concat());
            assert!(out.status.success(), "{how:?}: {}", said(&out));
        }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

const LIBRARY: &str = r#"type Song = { title ∈ String, next ∈ Song ∪ Null }

count = 0

Add { title ∈ String, note ∈ String ∪ Null } =>
    count = count + 1
    if title = "", return Exception { message = "no title" }
    if count > 1, return Added { at = count, more = true }
    return Added { at = count }

Take { song ∈ Song, … } =>
    if song.title = "x", return Taken
    return song
"#;

#[test]
fn a_build_writes_what_the_module_takes_and_answers() {
    let dir = Dir::new("writes");
    let manifest = dir.library(LIBRARY);
    assert_eq!(manifest["handlers"], serde_json::json!(["Add", "Take"]));
    let known = &manifest["capabilities"];
    assert_eq!(known["schema_version"], 2);
    let field = |name: &str, label: &str| serde_json::json!({"wire_name": name, "type": label});
    assert_eq!(
        known["handler_contracts"],
        serde_json::json!([
            {
                "name": "Add",
                "fields": [field("title", "String"), field("note", "String ∪ Null")],
                "answers": [{
                    "name": "Added",
                    "fields": [field("at", "Number"), field("more", "Boolean ∪ Null")],
                }],
            },
            {
                "name": "Take",
                "fields": [field("song", "{ title ∈ String, next ∈ Any }")],
                "other_fields": true,
                "answers": [{ "name": "Taken", "fields": [] }],
                "other_answers": true,
            },
        ])
    );
    // And a program that links it is checked against that.
    dir.write(
        "main.code",
        "link \"./lib.so\" as lib\n\nsend Add { title = 1 } to lib\n",
    );
    let out = dir.code(&["run", "main.code"]);
    assert!(!out.status.success());
    assert!(said(&out).contains("'title'"), "{}", said(&out));
}

/// A name is what its label says, also where it is given what may be anything:
/// that is looked at where it is given.
#[test]
fn a_labelled_name_is_answered_as_its_label() {
    let dir = Dir::new("labelled");
    let manifest = dir.library(
        "kept ∈ Array of { at ∈ Number, … } = []\nnone = []\n\n\
         Keep { particle ∈ Particle } =>\n    kept = particle.items\n    return Kept\n\n\
         Look =>\n    return Seen { kept = kept, none = none }\n",
    );
    let field = |name: &str, label: &str| serde_json::json!({"wire_name": name, "type": label});
    assert_eq!(
        manifest["capabilities"]["handler_contracts"][1]["answers"],
        serde_json::json!([{
            "name": "Seen",
            "fields": [field("kept", "Array of { at ∈ Number, … }"), field("none", "Array")],
        }])
    );
}

#[test]
fn a_build_does_not_write_over_a_file_of_somebody_s() {
    let dir = Dir::new("keeps");
    dir.write("lib.code", LIBRARY);
    dir.write("lib.json", "{\"mine\": true}");
    let out = dir.code(&["build", "lib.code", "--target", "shared", "-o", "lib.so"]);
    assert!(!out.status.success());
    assert!(said(&out).contains("something else"), "{}", said(&out));
    assert_eq!(dir.read("lib.json"), "{\"mine\": true}");
    assert!(!dir.0.join("lib.so").exists());
}

/// One emit whose answer is not what the contract says, and what is told.
fn told(particle: &str, message: &str) -> String {
    format!(
        "link \"./lib.so\" as lib\n\ntold = \"\"\nsend {particle} to lib get answer\n\
         if answer ∈ Exception, told = answer.message\nassert told = \"{message}\"\n"
    )
}

#[test]
fn an_answer_that_is_not_what_the_contract_says_is_an_exception() {
    let dir = Dir::new("held");
    dir.library(LIBRARY);
    let honest = dir.read("lib.json");
    let add = "Add { title = \"a\" }";
    let who = "'Add' of module 'lib'";

    // An Exception is every handler's to answer.
    dir.runs(&told("Add { title = \"\" }", "no title"));

    let lying = |from: &str, to: &str, message: &str| {
        assert!(honest.contains(from), "{from}");
        dir.write("lib.json", &honest.replacen(from, to, 1));
        dir.runs(&told(add, message));
    };
    lying(
        "\"type\": \"Number\"",
        "\"type\": \"String\"",
        &format!("{who} says it answers 'at' ∈ String, and did not"),
    );
    lying(
        "\"wire_name\": \"at\"",
        "\"wire_name\": \"place\"",
        &format!("{who} says it answers 'place' ∈ Number, and did not"),
    );
    lying(
        "\"name\": \"Added\"",
        "\"name\": \"Put\"",
        &format!("{who} answered 'Added', and its contract says Put"),
    );
}

/// The answer that is not taken is let go of once. Let go of twice, its block
/// was the next value's as well, which a page found out as a crash much later.
/// Answers of many sizes, so that one is of the size of the refusal.
#[test]
fn an_answer_that_is_not_taken_is_let_go_of_once() {
    let dir = Dir::new("once");
    let fields: Vec<String> = (1..160).step_by(5).map(|size| "a".repeat(size)).collect();
    let mut library = String::new();
    let mut program = String::from("link \"./lib.so\" as lib\n\n");
    for (at, field) in fields.iter().enumerate() {
        library += &format!("Ask{at} =>\n    return Added {{ {field} = {at} }}\n\n");
        program += &format!(
            "told{at} = \"\"\nsend Ask{at} to lib get answer{at}\n\
             if answer{at} ∈ Exception, told{at} = answer{at}.message\n"
        );
    }
    for at in 0..fields.len() {
        program += &format!(
            "assert told{at} = \"'Ask{at}' of module 'lib' answered 'Added', and its contract says Put\"\n"
        );
    }
    dir.library(&library);
    let honest = dir.read("lib.json");
    dir.write("lib.json", &honest.replace("\"Added\"", "\"Put\""));
    dir.write("main.code", &program);
    let out = dir.code(&["run", "--no-check", "main.code"]);
    assert!(out.status.success(), "{}", said(&out));
}
