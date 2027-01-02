// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The CLI's shape: what `run`/`build` do with a file against a directory,
//! and what asking for help answers.
//!
//! One command each, taking either: a file is itself, a directory is its
//! `main.code`. The kind decides one thing only — where `build` writes, which
//! is beside the source for a file and `build/` for a project — so the tests
//! are about which of those two rules applied.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-app-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn code(dir: &PathBuf, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run code")
}

#[test]
fn run_finds_a_projects_entry_point() {
    let dir = temp_dir("run");
    assert!(code(&dir, &["init", "demo"]).status.success());

    let out = code(&dir, &["run", "demo"]);
    assert!(
        out.status.success(),
        "code run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // No directory at all means the one you are standing in.
    let project = dir.join("demo");
    assert!(code(&project, &["run"]).status.success());

    // A directory with no main.code says so, rather than reporting a missing
    // file the user never named.
    let empty = dir.join("empty");
    fs::create_dir_all(&empty).expect("create empty dir");
    let out = code(&dir, &["run", "empty"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("main.code"),
        "the error should name the entry point: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// The label a newcomer writes first and then contradicts. Refused before
/// anything runs, in both ways of running; `--no-check` runs it as before,
/// and what that leaves in the cache never answers a run that checks.
#[test]
fn a_contradicted_label_is_refused_before_it_runs() {
    let dir = temp_dir("checked-run");
    fs::write(dir.join("main.code"), "port ∈ Number = \"8080\"\n").expect("write program");

    for round in 0..2 {
        let unchecked = code(&dir, &["run", "--no-check"]);
        // Not looked at first, it runs, and is held to its label there.
        assert_eq!(
            String::from_utf8_lossy(&unchecked.stderr).lines().next(),
            Some("error: 'port' expects Number, and the string it is given is not one")
        );
        for args in [&["run"][..], &["run", "--interpret"]] {
            let refused = code(&dir, args);
            assert!(!refused.status.success(), "{args:?} ran it (round {round})");
            assert_eq!(
                String::from_utf8_lossy(&refused.stderr).trim_end(),
                "error: field 'port' expects Number, but the statically known value is String \
                 — if it may be that too, label it `Number ∪ String` [type-mismatch]\n --> main.code:1:1\n  |\n1 | port ∈ Number = \"8080\"\n  | ^",
                "{args:?}"
            );
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn every_proven_error_is_reported_at_once() {
    let dir = temp_dir("checked-run-several");
    fs::write(
        dir.join("main.code"),
        "Grade { score ∈ Number } =>\n    return Ack {}\n\nsend Grdae { score = 88 } to this\nsend Grade { scoer = 88 } to this\n",
    )
    .expect("write program with two typos");

    let refused = code(&dir, &["run"]);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success());
    assert_eq!(stderr.matches("error: ").count(), 2, "{stderr}");
    assert!(
        stderr.contains("[unknown-handler]\n --> main.code:4:1"),
        "{stderr}"
    );
    assert!(
        stderr.contains("[missing-field]\n --> main.code:5:1"),
        "{stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_check_leaves_dynamic_particles_to_runtime() {
    let dir = temp_dir("checked-run-dynamic");
    fs::write(
        dir.join("main.code"),
        "Known { left ∈ Any } =>\n    return Ack { left = left }\n\nparticle = Known {}\nsend particle to this get result\nassert result ∈ Ack\nassert result.left = null\n",
    )
    .expect("write dynamically dispatched particle");

    let dynamic = code(&dir, &["run"]);
    assert!(
        dynamic.status.success(),
        "a dynamic particle is the runtime's: {}",
        String::from_utf8_lossy(&dynamic.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn strict_says_what_became_of_it() {
    let dir = temp_dir("strict-is-gone");
    fs::write(dir.join("main.code"), "x = 1\n").expect("write program");
    let mut commands = vec!["run"];
    if cfg!(feature = "llvm") {
        commands.push("build");
    }
    for command in commands {
        let refused = code(&dir, &[command, "--strict"]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success());
        assert!(
            stderr.contains("no --strict any more") && stderr.contains("can be dropped"),
            "{stderr}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(feature = "llvm")]
#[test]
fn building_a_directory_writes_into_build() {
    let dir = temp_dir("build");
    assert!(code(&dir, &["init", "demo"]).status.success());

    let out = code(&dir, &["build", "demo"]);
    assert!(
        out.status.success(),
        "code build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Named for the project, not for `main` — every app's entry file has the
    // same name, so `build/main` would say nothing.
    let artifact = dir.join(format!("demo/build/demo{}", std::env::consts::EXE_SUFFIX));
    assert!(
        artifact.is_file(),
        "expected demo/build/demo{}, found: {:?}",
        std::env::consts::EXE_SUFFIX,
        fs::read_dir(dir.join("demo/build")).map(|d| d.count())
    );
    assert!(
        Command::new(&artifact)
            .status()
            .expect("run the artifact")
            .success(),
        "the built app did not run"
    );

    // `.` has no name of its own, so the project name comes from the
    // filesystem rather than from the argument.
    let project = dir.join("demo");
    assert!(code(&project, &["build", "."]).status.success());
    assert!(project
        .join(format!("build/demo{}", std::env::consts::EXE_SUFFIX))
        .is_file());

    // `-o` still wins, and takes the artifact out of `build/` entirely.
    assert!(code(&project, &["build", ".", "-o", "elsewhere"])
        .status
        .success());
    assert!(project.join("elsewhere").is_file());

    // `--output` is the same flag spelled long.
    assert!(code(&project, &["build", ".", "--output", "longform"])
        .status
        .success());
    assert!(project.join("longform").is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(feature = "llvm")]
#[test]
fn a_build_refuses_a_field_typo_before_writing_an_artifact() {
    let dir = temp_dir("checked-build");
    fs::write(
        dir.join("main.code"),
        "Grade { score ∈ Number } =>\n    return Ack {}\n\nsend Grade { scoer = 88 } to this\n",
    )
    .expect("write program with a static field typo");

    let unchecked = code(&dir, &["build", ".", "--no-check", "-o", "unchecked"]);
    assert!(
        unchecked.status.success(),
        "--no-check must build it: {}",
        String::from_utf8_lossy(&unchecked.stderr)
    );
    assert!(dir.join("unchecked").is_file());

    for target in ["exe", "wasm"] {
        let refused = code(&dir, &["build", ".", "-t", target, "-o", "refused"]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{target} built it");
        assert!(
            stderr.contains("the send gives 'scoer': is that the one meant?")
                && stderr.contains("[missing-field]\n --> main.code:4:1"),
            "{target}: {stderr}"
        );
        assert!(
            !dir.join("refused").exists(),
            "{target}: the check comes before the artifact"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn help_is_an_answer_rather_than_an_error() {
    let dir = temp_dir("help");

    // Asking is never a failure: stdout, exit 0.
    for args in [&["--help"][..], &["-h"][..], &["help"][..]] {
        let out = code(&dir, args);
        assert!(out.status.success(), "`code {args:?}` failed");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("code — the Code programming language"));
        assert!(text.contains("init [name]"), "help omits app: {text}");
        assert!(
            text.contains("install <name-or-url>"),
            "help omits module: {text}"
        );
        assert!(
            text.contains("handlers [path]"),
            "help omits handler catalog: {text}"
        );
        assert!(
            text.contains("check [path]"),
            "help omits handler checker: {text}"
        );
    }

    // Per-command help, both spellings — and after the command, since a help
    // flag should not have to be in the right position.
    for args in [
        &["build", "--help"][..],
        &["help", "build"][..],
        &["build", "x.code", "-h"][..],
    ] {
        let out = code(&dir, args);
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.contains("usage: code build [path]"),
            "expected build's help for {args:?}, got: {text}"
        );
        assert!(text.contains("--no-check"), "build help omits --no-check");
    }

    let run_help = code(&dir, &["run", "--help"]);
    assert!(run_help.status.success());
    assert!(
        String::from_utf8_lossy(&run_help.stdout).contains("--no-check"),
        "run help omits --no-check"
    );

    // No command at all is still a usage error, and an unknown one says where
    // to look rather than dumping everything.
    let out = code(&dir, &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage:"));

    let out = code(&dir, &["bogus"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("code --help"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn version_answers_to_all_three_spellings() {
    let dir = temp_dir("version");
    for args in [&["--version"][..], &["-v"][..], &["version"][..]] {
        let out = code(&dir, args);
        assert!(out.status.success(), "`code {args:?}` failed");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.starts_with("Code v")
                && text.ends_with(&format!(" (language {})\n", code::LANGUAGE_VERSION)),
            "expected a version line for {args:?}, got: {text}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handlers_describes_source_contracts_as_json() {
    let dir = temp_dir("handlers");
    fs::write(
        dir.join("main.code"),
        "Greet { who ∈ String as person } =>\n    return Greeting { text = \"hi $person\" }\n",
    )
    .expect("write handler source");

    let out = code(&dir, &["handlers"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "handlers command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.starts_with("{\n  \"schema_version\": 2,"),
        "got: {stdout}"
    );
    assert!(stdout.contains("\"name\": \"Greet\""), "got: {stdout}");
    assert!(stdout.contains("\"wire_name\": \"who\""), "got: {stdout}");
    assert!(
        stdout.contains("\"binding_name\": \"person\""),
        "got: {stdout}"
    );
    assert!(
        stdout.contains("\"type\": \"String\""),
        "typed contract missing from catalog: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handlers_lists_the_names_a_source_emits_to() {
    // A file may send to modules that another file of its program links: the
    // list names them from the parsed source, without running anything.
    let dir = temp_dir("handlers-emits");
    fs::write(
        dir.join("main.code"),
        "link \"native.so\" as store\n\nRemind { text ∈ String } =>\n    send Notify { message = text } to push get sent\n    send Save { text = text } to store get saved\n    send Again {} to this get again\n    return Done {}\n",
    )
    .expect("write source");
    fs::write(dir.join("native.so"), b"not a real shared library").expect("write native marker");
    fs::write(
        dir.join("native.json"),
        r#"{"name": "native", "version": "1.0.0", "abi_version": 1, "handlers": ["Save"], "vars": [], "platforms": {}}"#,
    )
    .expect("write native manifest");
    let out = code(&dir, &["handlers"]);
    assert!(
        out.status.success(),
        "handlers command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let document: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("catalog must be valid JSON");
    assert_eq!(document["emits"], serde_json::json!(["push", "store"]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handlers_say_what_is_written_above_them() {
    let dir = temp_dir("handlers-comments");
    fs::write(
        dir.join("module.code"),
        "| Far from it.\n\n| Says \"hi\".\nHello {} =>\n    return Said {}\n",
    )
    .expect("write linked module");
    fs::write(
        dir.join("main.code"),
        "link \"module.code\" as module\n\n| With enough food, one cell is two.\n|\n| `food` in grams.\nDivide { food ∈ Number } =>\n    return Divided {}\n\nRest {} =>\n    return Rested {}\n",
    )
    .expect("write entry source");

    let out = code(&dir, &["handlers"]);
    assert!(out.status.success());
    let catalog: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("catalog must be valid JSON");
    let handlers = &catalog["handlers"];
    assert_eq!(handlers[0]["comment"], "Says \"hi\".");
    let divide = "With enough food, one cell is two.\n\n`food` in grams.";
    assert_eq!(handlers[1]["comment"], divide);
    assert_eq!(handlers[2].get("comment"), None);
    let modules = &catalog["modules"];
    let contracts = |at: usize| &modules[at]["capabilities"]["handler_contracts"];
    assert_eq!(contracts(0)[0]["comment"], divide);
    assert_eq!(contracts(1)[0]["comment"], "Says \"hi\".");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handlers_includes_linked_source_modules_in_source_order() {
    let dir = temp_dir("handlers-linked");
    fs::write(
        dir.join("module.code"),
        "FromModule { value ∈ Number } =>\n    return ModuleResult {}\n",
    )
    .expect("write linked module");
    fs::write(
        dir.join("main.code"),
        "link \"module.code\"\n\nFromMain {} =>\n    return MainResult {}\n",
    )
    .expect("write entry source");

    let out = code(&dir, &["handlers"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "handlers command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let module_at = stdout
        .find("\"name\": \"FromModule\"")
        .expect("linked handler in catalog");
    let main_at = stdout
        .find("\"name\": \"FromMain\"")
        .expect("entry handler in catalog");
    assert!(
        module_at < main_at,
        "catalog should preserve source order: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handlers_includes_explicit_native_capabilities_without_guessing() {
    let dir = temp_dir("handlers-native-capabilities");
    fs::write(dir.join("main.code"), "link \"native.so\" as native\n").expect("write entry source");
    fs::write(dir.join("native.so"), b"not a real shared library").expect("write native marker");
    fs::write(
        dir.join("native.json"),
        r#"{
          "name": "native",
          "version": "1.0.0",
          "abi_version": 1,
          "handlers": ["Config", "Fetch"],
          "vars": [],
          "setup": "Config",
          "capabilities": {
            "schema_version": 2,
            "effects": ["network"],
            "timeouts": {"Fetch": 2500},
            "handler_contracts": [
              {"name": "Fetch", "fields": [{"wire_name": "url", "type": "String"}], "answers": [{"name": "Response", "fields": []}]}
            ]
          },
          "platforms": {}
        }"#,
    )
    .expect("write native manifest");

    let first = code(&dir, &["handlers"]);
    let second = code(&dir, &["handlers"]);
    assert!(
        first.status.success(),
        "handlers command failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(first.stdout, second.stdout, "catalog output must be stable");
    let document: serde_json::Value =
        serde_json::from_slice(&first.stdout).expect("catalog must be valid JSON");
    assert_eq!(document["schema_version"], 2);
    assert_eq!(document["modules"][1]["kind"], "native");
    let stdout = String::from_utf8_lossy(&first.stdout);
    assert!(stdout.contains("\"kind\": \"native\""), "got: {stdout}");
    assert!(stdout.contains("\"effects\": ["), "got: {stdout}");
    assert!(
        stdout.contains("\"handler\": \"Config\""),
        "setup metadata missing: {stdout}"
    );
    assert!(
        stdout.contains("\"Fetch\": 2500"),
        "timeout metadata missing: {stdout}"
    );
    assert!(
        stdout.contains("{\"name\": \"Response\", \"fields\": []}"),
        "contract missing: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handlers_rejects_unsupported_native_capability_metadata() {
    let dir = temp_dir("handlers-native-capabilities-version");
    fs::write(dir.join("main.code"), "link \"native.so\" as native\n").expect("write entry source");
    fs::write(dir.join("native.so"), b"not a real shared library").expect("write native marker");
    fs::write(
        dir.join("native.json"),
        r#"{
          "name": "native", "version": "1.0.0", "abi_version": 1,
          "handlers": [], "vars": [],
          "capabilities": {"schema_version": 99},
          "platforms": {}
        }"#,
    )
    .expect("write unsupported manifest");

    let out = code(&dir, &["handlers"]);
    assert!(
        !out.status.success(),
        "unsupported metadata must fail clearly"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unsupported module capability metadata schema"),
        "got: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_reports_unknown_local_handler_as_json() {
    let dir = temp_dir("check-handler");
    fs::write(
        dir.join("main.code"),
        "Grade { score ∈ Number } =>\n    return Ack {}\n\nsend Grdae { score = 88 } to this get result\n",
    )
    .expect("write check source");

    let out = code(&dir, &["check"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "an unknown handler should fail check"
    );
    assert!(
        stdout.starts_with("{\n  \"schema_version\": 1,"),
        "check should emit JSON on stdout: {stdout}"
    );
    assert!(
        stdout.contains("\"code\": \"unknown-handler\""),
        "got: {stdout}"
    );
    assert!(stdout.contains("\"severity\": \"error\""), "got: {stdout}");
    assert!(stdout.contains("Grdae"), "got: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_reports_utf8_safe_source_locations_as_json() {
    let dir = temp_dir("check-location");
    fs::write(
        dir.join("main.code"),
        "Grade { é ∈ String, score ∈ Number } =>\n    return Ack {}\n\nsend Grade { é = \"ok\", score = \"high\" } to this\n",
    )
    .expect("write source with a multibyte identifier");

    let out = code(&dir, &["check"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "a typed field of the wrong kind should fail check"
    );
    assert!(
        stdout.contains("\"code\": \"type-mismatch\""),
        "got: {stdout}"
    );
    assert!(
        stdout.contains(
            "\"location\": {\"file\": \"main.code\", \"line\": 4, \"column\": 24, \"end_line\": 4, \"end_column\": 38},\n      \"declared_at\": {\"file\": \"main.code\", \"line\": 1, \"column\": 21, \"end_line\": 1, \"end_column\": 35}"
        ),
        "location should use character columns and the entry origin: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_reports_linked_source_locations_as_json() {
    let dir = temp_dir("check-linked-location");
    fs::write(
        dir.join("module.code"),
        "Known { extra ∈ String } =>\n    return Ack {}\n\nsend Known { extra = 1 } to this\n",
    )
    .expect("write linked module");
    fs::write(dir.join("main.code"), "link \"module.code\"\n").expect("write entry source");

    let out = code(&dir, &["check"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "a wrong field in a linked file should fail check"
    );
    assert!(
        stdout.contains("\"code\": \"type-mismatch\""),
        "got: {stdout}"
    );
    assert!(
        stdout.contains(
            "\"location\": {\"file\": \"module.code\", \"line\": 4, \"column\": 14, \"end_line\": 4, \"end_column\": 23}"
        ),
        "linked diagnostics should use the linked source origin: {stdout}"
    );
    assert!(!stdout.contains("\"file\": \"main.code\""), "got: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_accepts_a_known_local_handler() {
    let dir = temp_dir("check-known-handler");
    fs::write(
        dir.join("main.code"),
        "Known {} =>\n    return Ack {}\n\nsend Known {} to this get result\n",
    )
    .expect("write check source");

    let out = code(&dir, &["check"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "known handler should pass check: {stdout}"
    );
    assert!(stdout.contains("\"diagnostics\": []"), "got: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_reports_typed_handler_contract_violations_as_json() {
    let dir = temp_dir("check-types");
    fs::write(
        dir.join("main.code"),
        "Grade { score ∈ Number } =>\n    return Ack {}\n\nsend Grade { score = \"bad\" } to this\nsend Grade { scoer = 1 } to this\n",
    )
    .expect("write typed check source");

    let out = code(&dir, &["check"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "invalid typed contract should fail check"
    );
    assert!(
        stdout.contains("\"code\": \"type-mismatch\""),
        "got: {stdout}"
    );
    assert!(stdout.contains("\"expected\": \"Number\""), "got: {stdout}");
    assert!(stdout.contains("\"actual\": \"String\""), "got: {stdout}");
    assert!(
        stdout.contains("\"code\": \"missing-field\""),
        "got: {stdout}"
    );
    assert!(stdout.contains("\"actual\": \"scoer\""), "got: {stdout}");
    assert!(
        stdout.contains("\"suggestion\": \"score\""),
        "got: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A linked file's handlers are reached by the name of its link, and the
/// linking file's the same way, by a link of it. Downward,
/// transitive and upward, checked from a different directory.
#[test]
fn check_sees_handlers_in_linked_files() {
    let dir = temp_dir("check-linked-handlers");
    fs::create_dir_all(dir.join("lib")).expect("create lib dir");
    fs::write(
        dir.join("lib/leaf.code"),
        "Leaf { n ∈ Number } =>\n    return Leafed { value = n * 10 }\n",
    )
    .expect("write leaf module");
    fs::write(
        dir.join("mid.code"),
        "link \"lib/leaf.code\" as leaf\nlink \"main.code\" as main\n\nMid { n ∈ Number } =>\n    send Leaf { n = n } to leaf get l\n    send FromMain { n = l.value } to main get m\n    return m\n",
    )
    .expect("write mid module");
    fs::write(
        dir.join("main.code"),
        "link \"mid.code\" as mid\n\nFromMain { n ∈ Number } =>\n    return Main { value = n + 1 }\n\nsend Mid { n = 1 } to mid get b\nassert b.value = 11\n",
    )
    .expect("write entry source");

    // The program really runs this way; the checker must agree with it.
    let run = code(&dir, &["run", "main.code"]);
    assert!(
        run.status.success(),
        "linked handlers should run: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let elsewhere = temp_dir("check-linked-handlers-cwd");
    let entry = dir.join("main.code");
    let out = code(&elsewhere, &["check", entry.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "handlers in linked files should be known: {stdout}"
    );
    assert!(stdout.contains("\"diagnostics\": []"), "got: {stdout}");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&elsewhere);
}

/// Seeing linked handlers is not seeing everything: a name no file defines
/// is still unknown, a linked handler's contract is still checked, and a
/// file's typed bindings stay its own.
#[test]
fn check_still_reports_what_linked_files_do_not_define() {
    let dir = temp_dir("check-linked-negative");
    fs::write(
        dir.join("module.code"),
        "Typed { score ∈ Number } =>\n    return Ack {}\n\nsend Typed { score = label } to this\n",
    )
    .expect("write linked module");
    fs::write(
        dir.join("main.code"),
        "link \"module.code\" as part\n\nlabel ∈ String = \"a\"\n\nsend Tpyed { score = 1 } to part\nsend Typed { score = \"bad\" } to part\nsend Typed { scoer = 1 } to part\n",
    )
    .expect("write entry source");

    let out = code(&dir, &["check"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "real errors should fail: {stdout}");
    assert!(
        stdout.contains("no handler named 'Tpyed' is defined for `to part` (try 'Typed')"),
        "got: {stdout}"
    );
    assert!(
        stdout.contains("\"code\": \"missing-field\""),
        "got: {stdout}"
    );
    // Exactly one mismatch: the entry's `\"bad\"`. The module's `label` is
    // not the entry's String — the entry's binding does not reach it.
    assert_eq!(
        stdout.matches("\"code\": \"type-mismatch\"").count(),
        1,
        "got: {stdout}"
    );
    assert!(stdout.contains("\"actual\": \"String\""), "got: {stdout}");
    // Said where the emit gives the value, and beside it the label that
    // breaks, in the file that declares it.
    assert!(
        stdout.contains(
            "\"location\": {\"file\": \"main.code\", \"line\": 6, \"column\": 14, \"end_line\": 6, \"end_column\": 27},\n      \"declared_at\": {\"file\": \"module.code\", \"line\": 1, \"column\": 9, \"end_line\": 1, \"end_column\": 23}"
        ),
        "the mismatch should point at the emit and at Typed's label: {stdout}"
    );
    assert!(
        stdout.contains("\"location\": {\"file\": \"main.code\", \"line\": 7, \"column\": 1,"),
        "the missing field should point at the emit: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Two entries in one directory are two programs: a handler one of them
/// links does not become known to the other. And two files may link each
/// other.
#[test]
fn check_keeps_independent_entries_apart() {
    let dir = temp_dir("check-linked-roots");
    fs::write(dir.join("helper.code"), "Helped {} =>\n    return Ack {}\n").expect("write helper");
    fs::write(
        dir.join("with.code"),
        "link \"helper.code\" as helper\n\nsend Helped {} to helper\n",
    )
    .expect("write linking entry");
    fs::write(dir.join("without.code"), "send Helped {} to this\n").expect("write unlinked entry");
    fs::write(dir.join("cycle_a.code"), "link \"cycle_b.code\"\n").expect("write cycle a");
    fs::write(dir.join("cycle_b.code"), "link \"cycle_a.code\"\n").expect("write cycle b");

    let with = code(&dir, &["check", "with.code"]);
    assert!(
        with.status.success(),
        "got: {}",
        String::from_utf8_lossy(&with.stdout)
    );
    let without = code(&dir, &["check", "without.code"]);
    let stdout = String::from_utf8_lossy(&without.stdout);
    assert!(!without.status.success(), "got: {stdout}");
    assert!(
        stdout.contains("no handler named 'Helped'"),
        "got: {stdout}"
    );

    let cycle = code(&dir, &["check", "cycle_a.code"]);
    let stdout = String::from_utf8_lossy(&cycle.stdout);
    assert!(cycle.status.success(), "got: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// `code trace` interprets a program and reports every particle boundary it
/// crossed, in call order, with no clock or address in the output — a trace an
/// agent can diff between two runs.
#[test]
fn trace_records_particle_boundaries_as_deterministic_json() {
    let dir = temp_dir("trace");
    fs::write(
        dir.join("main.code"),
        "Greet { who ∈ String } =>\n    send Linked to core get n\n    return Greeting { size = 3 }\n\nsend Greet { who = \"abc\" } to this get answer\nassert answer.size = 3\n",
    )
    .expect("write traced source");

    let out = code(&dir, &["trace"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "trace command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.starts_with("{\n  \"schema_version\": 1,"),
        "got: {stdout}"
    );
    let greet_at = stdout
        .find("\"particle_class\": \"Greet\"")
        .expect("the handler boundary is traced");
    let length_at = stdout
        .find("\"particle_class\": \"Linked\"")
        .expect("the core boundary is traced");
    assert!(
        greet_at < length_at,
        "events should be ordered by call order: {stdout}"
    );
    assert!(stdout.contains("\"target\": \"this\""), "got: {stdout}");
    assert!(stdout.contains("\"target\": \"core\""), "got: {stdout}");
    // The nested core emit happened inside the handler, and says so — that is
    // what makes a replay able to skip it rather than run it twice.
    assert!(stdout.contains("\"depth\": 1"), "got: {stdout}");
    assert!(
        stdout.contains("\"answer\": {\"_class\":\"Greeting\",\"size\":3}"),
        "the answer travels with the boundary: {stdout}"
    );

    // Deterministic: the same program traced twice says exactly the same thing.
    let again = code(&dir, &["trace"]);
    assert_eq!(stdout, String::from_utf8_lossy(&again.stdout));

    let _ = fs::remove_dir_all(&dir);
}

/// A trace is a test: `code replay` sends the recorded particles back at the
/// program's real handlers and compares the real answers.
#[test]
fn replay_reruns_recorded_particles_and_catches_a_changed_answer() {
    let dir = temp_dir("replay");
    fs::write(
        dir.join("main.code"),
        "Greet { who ∈ String } =>\n    send Linked to core get n\n    return Greeting { size = 3 }\n\nsend Greet { who = \"abc\" } to this get answer\nassert answer.size = 3\n",
    )
    .expect("write traced source");

    let out = code(&dir, &["trace", ".", "-o", "trace.json"]);
    assert!(
        out.status.success(),
        "trace -o failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.join("trace.json").is_file(), "trace file not written");

    let out = code(&dir, &["replay", "trace.json"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "replaying an unchanged program should pass: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.starts_with("{\n  \"schema_version\": 1,"),
        "got: {stdout}"
    );
    assert!(stdout.contains("\"status\": \"match\""), "got: {stdout}");
    assert!(
        stdout.contains("\"replayed\": 1"),
        "only the top-level boundary is a replay case: {stdout}"
    );
    assert!(
        stdout.contains("\"skipped\": 1"),
        "a nested boundary is skipped rather than run twice: {stdout}"
    );

    // Change what the handler answers, and the recorded trace is the
    // regression test that notices.
    fs::write(
        dir.join("main.code"),
        "Greet { who ∈ String } =>\n    return Greeting { size = 99 }\n\nsend Greet { who = \"abc\" } to this get answer\n",
    )
    .expect("rewrite handler");

    let out = code(&dir, &["replay", "trace.json"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "a changed answer should fail replay: {stdout}"
    );
    assert!(stdout.contains("\"status\": \"mismatch\""), "got: {stdout}");
    assert!(stdout.contains("\"mismatched\": 1"), "got: {stdout}");
    assert!(
        stdout.contains("\"size\":99"),
        "the actual answer is reported: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `code test` runs a project's fixtures on the convention this repository's
/// own suite already uses: a fixture passes by finishing, and a `fail_*.code`
/// fixture passes by not finishing. Nothing declares anything — the language
/// has `assert`, so a test is just a program.
#[test]
fn test_runs_fixtures_on_the_fail_prefix_convention() {
    let dir = temp_dir("test-cmd");
    let tests = dir.join("tests");
    fs::create_dir_all(&tests).expect("create tests/");
    fs::write(tests.join("passes.code"), "x = 1\nassert x = 1\n").unwrap();
    fs::write(tests.join("fail_asserts.code"), "x = 1\nassert x = 2\n").unwrap();

    let out = code(&dir, &["test"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "both fixtures did what their names say:\n{stdout}"
    );
    assert!(stdout.contains("2 passed, 0 failed"), "got:\n{stdout}");

    // A fixture that stops without saying it would is the failure.
    fs::write(tests.join("breaks.code"), "x = 1\nassert x = 2\n").unwrap();
    let out = code(&dir, &["test"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "a broken fixture should fail the run:\n{stdout}"
    );
    let breaks = Path::new("tests").join("breaks.code");
    assert!(
        stdout.contains(&format!("FAIL  {}", breaks.display())),
        "got:\n{stdout}"
    );
    assert!(stdout.contains("2 passed, 1 failed"), "got:\n{stdout}");
    // The reason travels with the failure, not just the verdict.
    assert!(stdout.contains("assertion failed"), "got:\n{stdout}");

    // A fixture that does not even parse is reported like any other stop,
    // and the run carries on to the fixtures after it. Each fixture is
    // interpreted in a child process precisely so that it can fail as hard
    // as it likes — a `link`ed native module that dies takes its host down
    // with it, and in-process that would take the whole report along.
    fs::write(tests.join("breaks.code"), "= = =\n").unwrap();
    let out = code(&dir, &["test"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "got:\n{stdout}");
    assert!(
        stdout.contains(&format!("FAIL  {}", breaks.display())),
        "got:\n{stdout}"
    );
    let passes = Path::new("tests").join("passes.code");
    assert!(
        stdout.contains(&format!("ok    {}", passes.display())),
        "the fixtures after a hard failure still run:\n{stdout}"
    );
    fs::remove_file(tests.join("breaks.code")).unwrap();

    // ...and so is a `fail_` fixture that quietly succeeds.
    fs::write(tests.join("fail_but_passes.code"), "assert 1 = 1\n").unwrap();
    let out = code(&dir, &["test"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "got:\n{stdout}");
    assert!(stdout.contains("should not have"), "got:\n{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A file of a program is tested alone, with what it links or with something
/// else in its place.
#[test]
fn test_lets_a_fixture_link_a_part_of_the_program() {
    let dir = temp_dir("test-part");
    fs::create_dir_all(dir.join("tests/fakes")).unwrap();
    let part = "link \"notes.code\" as notes\n\n\
                Keep { n ∈ Number } =>\n    send Note { n = n } to notes get noted\n    return Kept { size = noted.size + 1 }\n";
    fs::write(dir.join("part.code"), part).unwrap();
    let note = |size: &str| format!("Note {{ n ∈ Number }} => return Noted {{ size = {size} }}\n");
    fs::write(dir.join("notes.code"), note("100")).unwrap();
    fs::write(dir.join("tests/fakes/notes.code"), note("n")).unwrap();
    let asks =
        |size: u32| format!("send Keep {{ n = 1 }} to part get kept\nassert kept.size = {size}\n");
    let real = format!("link \"../part.code\" as part\n{}", asks(101));
    fs::write(dir.join("tests/real.code"), real).unwrap();
    let faked = format!(
        "link \"fakes/notes.code\" as fake\nlink \"../part.code\" as part\n    use fake for notes\n{}",
        asks(2)
    );
    fs::write(dir.join("tests/faked.code"), faked).unwrap();

    let out = code(&dir, &["test"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "got:\n{said}");

    // What stands in for a module does what is asked of that one.
    fs::write(dir.join("tests/fakes/notes.code"), "Other => return Done\n").unwrap();
    let out = code(&dir, &["test"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success() && said.contains("Note"), "{said}");
    let _ = fs::remove_dir_all(&dir);
}

/// Two names for one module, which was two modules before 3.0.
#[test]
fn check_warns_of_two_names_for_one_module() {
    let dir = temp_dir("check-linked-twice");
    fs::write(dir.join("part.code"), "Hit => return Done\n").unwrap();
    let hits = "send Hit to one\nsend Hit to other\n";
    let found = |text: String| {
        fs::write(dir.join("main.code"), text).unwrap();
        let out = code(&dir, &["check"]);
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let twice = found(format!(
        "link \"part.code\" as one\nlink \"part.code\" as other | too\n{hits}"
    ));
    assert!(
        twice.contains("\"code\": \"linked-twice\"")
            && twice.contains("'other' and 'one' are one and the same")
            && twice.contains("\"line\": 2, \"column\": 1, \"end_line\": 2, \"end_column\": 26"),
        "{twice}"
    );
    let new = found(format!(
        "link \"part.code\" as one\nlink new \"part.code\" as other\n{hits}"
    ));
    assert!(new.contains("\"diagnostics\": []"), "{new}");
    let _ = fs::remove_dir_all(&dir);
}

/// Named paths are taken as given, and a project with no `tests/` is told
/// that rather than silently passing.
#[test]
fn test_takes_explicit_paths_and_says_when_there_is_no_tests_dir() {
    let dir = temp_dir("test-paths");
    fs::write(dir.join("lone.code"), "assert 1 = 1\n").unwrap();

    let out = code(&dir, &["test", "lone.code"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed, 0 failed"));

    let out = code(&dir, &["test"]);
    assert!(
        !out.status.success(),
        "no tests/ is a mistake worth reporting"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("tests/"),
        "the error should name what it looked for"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// The module commands are spelled `install` / `uninstall` / `list`, the same
/// three words `cdlvsm` uses. A second working spelling is exactly what there
/// must not be, so `remove`, `rm` and `ls` fail as unknown commands.
#[cfg(feature = "install")]
#[test]
fn the_module_commands_are_install_uninstall_list() {
    let dir = temp_dir("module-vocabulary");
    assert!(code(&dir, &["init"]).status.success());

    // `list` works with nothing installed, and needs no network to say so.
    let out = code(&dir, &["list"]);
    assert!(
        out.status.success(),
        "code list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("installed:"));

    // `uninstall` is idempotent, so it answers without a module installed.
    assert!(code(&dir, &["uninstall", "console"]).status.success());

    for old in ["ls", "rm", "remove"] {
        let out = code(&dir, &[old]);
        assert!(!out.status.success(), "`code {old}` should no longer run");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unknown command"),
            "`code {old}` should be an unknown command: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // The help names the surviving spellings and none of the old ones.
    let out = code(&dir, &["--help"]);
    let help = String::from_utf8_lossy(&out.stdout).to_string();
    for word in ["install ", "uninstall ", "list "] {
        assert!(help.contains(word), "help should mention `{word}`:\n{help}");
    }
    assert!(!help.contains("\n  ls "), "help still lists `ls`:\n{help}");
    assert!(
        !help.contains("\n  remove "),
        "help still lists `remove`:\n{help}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn build_takes_its_path_anywhere_among_the_flags() {
    let dir = temp_dir("build-order");
    fs::write(dir.join("ok.code"), "x = 1\nassert x = 1\n").expect("write source");
    let exe = format!("out{}", std::env::consts::EXE_SUFFIX);

    for args in [
        ["build", "ok.code", "--release", "-o", &exe],
        ["build", "--release", "ok.code", "-o", &exe],
        ["build", "-o", &exe, "--release", "ok.code"],
    ] {
        let out = code(&dir, &args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::remove_file(dir.join(&exe)).expect("the program was built");
    }

    let out = code(&dir, &["build", "ok.code", "other.code"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("one path, not 'other.code'"));
    let out = code(&dir, &["build", "--fast", "ok.code"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown argument '--fast'"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn format_fails_on_a_file_that_does_not_parse_unless_it_is_meant_to() {
    let dir = temp_dir("format-broken");
    fs::write(dir.join("broken.code"), "x = 1 2\n").expect("write source");
    fs::write(dir.join("fail_broken.code"), "x = 1 != 2\n").expect("write source");

    for args in [
        &["format", "broken.code"][..],
        &["format", "--check", "broken.code"],
    ] {
        let out = code(&dir, args);
        assert!(!out.status.success(), "{args:?} passed over a broken file");
        assert!(String::from_utf8_lossy(&out.stderr).contains("does not parse"));
    }
    let out = code(&dir, &["format", "--check", "fail_broken.code"]);
    assert!(
        out.status.success(),
        "a deliberate failure is only reported"
    );
    // One that means to use a refused spelling keeps it; any other is written
    // with the symbol.
    fs::write(dir.join("typed.code"), "x = 1 != 2\n").expect("write source");
    assert!(!code(&dir, &["format", "."]).status.success());
    let read = |name: &str| fs::read_to_string(dir.join(name)).expect("read back");
    assert_eq!(read("fail_broken.code"), "x = 1 != 2\n");
    assert_eq!(read("typed.code"), "x = 1 ≠ 2\n");

    let _ = fs::remove_dir_all(&dir);
}

/// `code test | head -1`: the reader has gone while there is still output to
/// write. The command ends there and does not call it a fault of its own.
#[test]
fn a_reader_that_leaves_early_is_no_panic() {
    use std::io::{BufRead, BufReader, Read};
    let dir = std::env::temp_dir().join(format!("code-left-early-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create a folder");
    for n in 0..30 {
        std::fs::write(dir.join(format!("t{n}.code")), "assert 1 + 1 = 2\n").expect("a test");
    }
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["test", "."])
        .current_dir(&dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("start code");
    let mut line = String::new();
    BufReader::with_capacity(1, child.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("a first line");
    assert!(line.starts_with("ok"), "{line}");
    let mut said = String::new();
    child
        .stderr
        .take()
        .expect("its errors")
        .read_to_string(&mut said)
        .expect("what it said");
    child.wait().expect("it ends");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(said, "");
}
