// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `send Exit { code } to core`: the status a program ends with, in both
//! backends, and who may not end one. That nothing after it runs is
//! `exit_ends_the_program.code`.
#![cfg(feature = "llvm")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("code-exit-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn write(&self, file: &str, text: &str) {
        fs::write(self.0.join(file), text).unwrap();
    }

    fn code(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_code"))
            .current_dir(&self.0)
            .env_remove("CODE_RUN")
            .env_remove("CODE_TEST")
            .args(args)
            .output()
            .unwrap()
    }

    fn status(&self, args: &[&str]) -> Option<i32> {
        self.code(args).status.code()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BOTH: [&[&str]; 2] = [&["run", "main.code"], &["run", "--interpret", "main.code"]];

#[test]
fn a_program_ends_with_the_status_it_gives() {
    let dir = Dir::new("status");
    for code in [0, 1, 7, 255] {
        dir.write(
            "main.code",
            &format!("send Exit {{ code = {code} }} to core\n"),
        );
        for how in BOTH {
            assert_eq!(dir.status(how), Some(code), "{how:?}");
        }
    }
}

/// A failure nobody took is lost, and the program ends well; one that wants
/// it otherwise says so.
#[test]
fn a_program_s_own_exception_handler_can_end_it() {
    let dir = Dir::new("failure");
    let fails = "n = 0\nassert n = 1\n";
    dir.write("main.code", fails);
    for how in BOTH {
        assert_eq!(dir.status(how), Some(0), "{how:?}");
    }
    let ends = "Exception { message ∈ String, … } =>\n    \
                send Exit { code = 3 } to core\n    return Done\n\n";
    dir.write("main.code", &format!("{ends}{fails}"));
    for how in BOTH {
        assert_eq!(dir.status(how), Some(3), "{how:?}");
    }
}

#[cfg(feature = "install")]
#[test]
fn a_module_does_not_end_the_program_that_links_it() {
    let dir = Dir::new("module");
    dir.write(
        "lib.code",
        "Leave =>\n    send Exit { code = 5 } to core get refused\n    \
         if refused ∈ Exception, return Stayed { message = refused.message }\n    \
         return Left\n",
    );
    let out = dir.code(&["build", "lib.code", "--target", "shared", "-o", "lib.so"]);
    assert!(out.status.success(), "{out:?}");
    dir.write(
        "main.code",
        "link \"./lib.so\" as lib\n\nsend Leave to lib get answer\n\
         if answer ∈ Stayed\n    \
         if answer.message = \"'Exit' ends a program that runs by itself, and this one is held \
         by another\", send Exit { code = 9 } to core\n",
    );
    for how in BOTH {
        let out = dir.code(how);
        assert_eq!(out.status.code(), Some(9), "{how:?}: {out:?}");
    }
}

#[test]
fn a_traced_program_that_ends_itself_leaves_its_trace() {
    let dir = Dir::new("trace");
    dir.write("main.code", "send Exit { code = 0 } to core\n");
    for how in [&["trace"][..], &["trace", "--compiled"]] {
        let out = dir.code(&[how, &["main.code"]].concat());
        assert!(out.status.success(), "{how:?}: {out:?}");
        let trace = String::from_utf8_lossy(&out.stdout);
        assert!(trace.contains("\"Exit\""), "{how:?}: {trace}");
    }
    dir.write("main.code", "send Exit { code = 2 } to core\n");
    for how in [&["trace"][..], &["trace", "--compiled"]] {
        assert_eq!(
            dir.status(&[how, &["main.code"]].concat()),
            Some(1),
            "{how:?}"
        );
    }
}
