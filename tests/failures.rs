// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
#![cfg(feature = "llvm")]
//! What becomes of a failure nobody asked about, in every way a program is run:
//! the program's `Exception … =>` takes it, or it is lost and nothing is said.
//! Whoever tests (`CODE_TEST`, `code test`) hears of it either way, or a test
//! could not fail.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Nobody takes it.
const LOST: &str = "Half { of ∈ Number } =>\n    return Answer { value = of / 0 }\n\n\
    send Half { of = 3 } to this get r\nassert r.value = 1\n";

/// An `assert` that does not hold, in a program that takes its failures.
const TAKEN: &str = "Exception { message ∈ String, … } =>\n    return Done\n\nassert 1 = 2\n";

/// What ends the top level, in a program that takes its failures: the line
/// under it is not run, and nothing else would tell of that.
const CUT_SHORT: &str =
    "Exception { message ∈ String, … } =>\n    return Done\n\nhalf = 1 / 0\nassert 1 = 2\n";

/// One that fails nowhere.
const FINE: &str = "Exception { message ∈ String, … } =>\n    return Done\n\nassert 1 = 1\n";

/// It starts no program, whoever asks: the module is not there.
const NO_START: &str = "link \"nowhere.so\" as gone\n";

/// What fails at the top goes to the program's own handler as it is, and
/// nothing under it runs: that handler sees all of it, and says so as 7.
const HEARD: &str = r#"Bad { n ∈ Any } =>
    return Exception { message = "no $n", more = { a = [n, "x$n"] } }
Exception { message ∈ String, more ∈ Any, … } =>
    if message = "no 4" and more = { a = [4, "x4"] }, send Exit { code = 7 } to core
    return Done
Outer { n ∈ Any } =>
    send Bad { n = n } to this
    return Done
send Outer { n = 4 } to this
send Exit { code = 1 } to core
"#;

#[path = "support/modules.rs"]
mod modules;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-failures-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the test's directory");
    dir
}

fn code(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_code"));
    command.args(args).current_dir(dir);
    command
}

/// The ways to run `main.code`, each ready to go.
fn ways(dir: &Path) -> Vec<(&'static str, Command)> {
    let mut ways = vec![
        ("interpreted", code(dir, &["run", "--interpret"])),
        ("built and run", code(dir, &["run"])),
    ];
    ways[1].1.env_remove("CODE_RUN");
    for (name, release) in [("built", false), ("released", true)] {
        let exe = dir.join(name);
        code::compile_file(
            &dir.join("main.code"),
            code::BuildTarget::Exe,
            &exe,
            release,
        )
        .expect("build it");
        let mut command = Command::new(exe);
        command.env("CODE_CHECK_LEAKS", "1");
        ways.push((name, command));
    }
    ways
}

fn err(ran: &Output) -> String {
    String::from_utf8_lossy(&ran.stderr).into_owned()
}

#[test]
fn a_failure_nobody_takes_is_lost_and_a_test_hears_of_it() {
    let dir = folder("ways");
    for (program, told) in [
        (LOST, Some("error: division by zero")),
        (TAKEN, Some("error: assertion failed")),
        (CUT_SHORT, Some("error: division by zero")),
        (FINE, None),
    ] {
        fs::write(dir.join("main.code"), program).unwrap();
        for (way, mut command) in ways(&dir) {
            let quiet = command.env_remove("CODE_TEST").output().unwrap();
            assert!(quiet.status.success(), "{way}: {program}{}", err(&quiet));
            assert_eq!(err(&quiet), "", "{way}: {program}");
            let tested = command.env("CODE_TEST", "1").output().unwrap();
            let said = err(&tested);
            match told {
                Some(words) => {
                    assert_eq!(tested.status.code(), Some(1), "{way}: {program}{said}");
                    assert!(said.starts_with(words), "{way}: {program}{said}");
                }
                None => assert!(tested.status.success(), "{way}: {program}{said}"),
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_failure_at_the_top_reaches_the_programs_own_handler_whole() {
    let dir = folder("heard");
    fs::write(dir.join("main.code"), HEARD).unwrap();
    for (way, mut command) in ways(&dir) {
        let ran = command.env_remove("CODE_TEST").output().unwrap();
        assert_eq!(ran.status.code(), Some(7), "{way}: {}", err(&ran));
    }
    let _ = fs::remove_dir_all(&dir);
}

/// What was emitted before the failure is heard, and the failure still told.
/// Each says something in its own way, and what it says.
const EMITTED: [(&str, &str, &str); 5] = [
    (
        "emit Print { value = \"before\" } to out\nx = 1 / 0\n",
        "before\n",
        "error: division by zero",
    ),
    (
        "Exception { message ∈ String, … } =>\n    emit Print { value = \"no: $message\" } to out\n    \
         return Done\nemit Print { value = \"before\" } to out\nx = 1 / 0\n",
        "before\nno: division by zero\n",
        "error: division by zero",
    ),
    // One in an event, with more behind it, and one that fails after it.
    (
        "Work =>\n    emit Print { value = \"working\" } to out\n    assert 1 = 2\n    return Done\n\
         Bad =>\n    x = 1 / 0\n    return Done\nemit Work\nemit Bad\n\
         emit Print { value = \"last\" } to out\n",
        "last\nworking\n",
        "error: assertion failed",
    ),
    // `Exit` there does not turn the failure into a success.
    (
        "Bye =>\n    send Exit { code = 0 } to core\n    return Done\nemit Bye\n\
         emit Print { value = \"never\" } to out\nassert 1 = 2\n",
        "",
        "error: assertion failed",
    ),
    // It always emits again, and ends all the same.
    (
        "Tick =>\n    emit Tick\n    return Done\nemit Tick\nassert 1 = 2\n",
        "",
        "error: assertion failed",
    ),
];

#[test]
fn what_was_emitted_before_a_failure_is_heard() {
    let dir = folder("emitted");
    modules::place(modules::build_so("console"), dir.join("console.so")).unwrap();
    for (program, heard, told) in EMITTED {
        let program = format!("link \"console.so\" as out\n{program}");
        fs::write(dir.join("main.code"), &program).unwrap();
        for (way, mut command) in ways(&dir) {
            let ran = command.env("CODE_TEST", "1").output().unwrap();
            let said = err(&ran);
            assert_eq!(ran.status.code(), Some(1), "{way}: {program}{said}");
            assert!(said.starts_with(told), "{way}: {program}{said}");
            let out = String::from_utf8_lossy(&ran.stdout);
            assert_eq!(out, heard, "{way}: {program}{said}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `code test` needs no variable set by whoever runs it.
#[test]
fn code_test_counts_every_failure() {
    let dir = folder("test");
    fs::create_dir_all(dir.join("tests")).unwrap();
    for (name, program, passes) in [
        ("lost", LOST, false),
        ("taken", TAKEN, false),
        ("cut_short", CUT_SHORT, false),
        ("fine", FINE, true),
    ] {
        let path = format!("tests/{name}.code");
        fs::write(dir.join(&path), program).unwrap();
        let ran = code(&dir, &["test", &path])
            .env_remove("CODE_TEST")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stdout).into_owned();
        assert_eq!(ran.status.success(), passes, "{said}");
        for way in ["interpreted:", "compiled:"] {
            assert_eq!(said.contains(way), !passes, "{said}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_program_that_cannot_start_always_says_so() {
    let dir = folder("start");
    fs::write(dir.join("main.code"), NO_START).unwrap();
    let ran = code(&dir, &["run", "--interpret"])
        .env_remove("CODE_TEST")
        .output()
        .unwrap();
    assert!(!ran.status.success());
    assert!(err(&ran).contains("nowhere"), "{}", err(&ran));
    let _ = fs::remove_dir_all(&dir);
}

const PAGE: &str = r#"
import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";
const host = createHost({});
const { instance } = await WebAssembly.instantiate(readFileSync("./main.wasm"), { env: host.env });
host.start(instance);
"#;

#[test]
fn a_page_is_the_same() {
    let present = |tool: &str| Command::new(tool).arg("--version").output().is_ok();
    if !present("node") || !present("clang") {
        eprintln!("skipped: needs node and clang");
        return;
    }
    let dir = folder("page");
    fs::write(dir.join("probe.mjs"), PAGE).unwrap();
    for (program, told) in [
        (LOST, true),
        (TAKEN, true),
        (CUT_SHORT, true),
        (FINE, false),
    ] {
        fs::write(dir.join("main.code"), program).unwrap();
        let out = dir.join("main.wasm");
        code::compile_file(&dir.join("main.code"), code::BuildTarget::Wasm, &out, false)
            .expect("build the page");
        let mut node = Command::new("node");
        node.arg("probe.mjs").current_dir(&dir);
        let quiet = node.env_remove("CODE_TEST").output().unwrap();
        assert!(quiet.status.success(), "{program}{}", err(&quiet));
        assert_eq!(err(&quiet), "", "{program}");
        let tested = node.env("CODE_TEST", "1").output().unwrap();
        assert_eq!(tested.status.success(), !told, "{program}{}", err(&tested));
    }
    let _ = fs::remove_dir_all(&dir);
}
