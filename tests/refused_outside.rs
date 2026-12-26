// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
#![cfg(feature = "llvm")]
//! What nobody else would hear is said, on stderr or the page's console, and
//! the program goes on: what a module or a page sends on its own and the
//! handler does not take, and a failure no name was given to.

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// `test_events` pushes `Tick { value }`, three of them.
const PUSHED: &str = "link \"test_events.so\" as ev\n\
    Tick { value ∈ String } =>\n    return Ack {}\n\
    emit Start { value = 3 } to ev get _\n\
    assert true\n";

const NO_FIELD: &str = "link \"test_events.so\" as ev\n\
    Tick {} =>\n    return Ack {}\n\
    emit Start { value = 1 } to ev get _\n\
    assert true\n";

/// An answer that is an Exception of the handler's own making is no refusal.
const ANSWERED: &str = "link \"test_events.so\" as ev\n\
    Tick { value } =>\n    return Exception { source = \"mine\", message = \"no\" }\n\
    emit Start { value = 1 } to ev get _\n\
    assert true\n";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-outside-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the test's directory");
    dir
}

fn said(what: &str, ran: &Output) -> Vec<String> {
    let err = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(ran.status.success(), "{what} did not go on: {err}");
    err.lines()
        .filter(|line| line.starts_with("warning: handler"))
        .map(str::to_string)
        .collect()
}

#[test]
fn what_a_module_pushed_and_was_not_taken_is_said() {
    let dir = folder("module");
    fs::copy(modules::build_so("test_events"), dir.join("test_events.so"))
        .expect("place test_events");
    let type_mismatch =
        "warning: handler 'Tick' takes 'value' ∈ String, and the number it is given is not one; \
                         what was sent is lost";
    let unknown = "warning: handler 'Tick' takes no field 'value'; what was sent is lost";
    for (name, program, wanted) in [
        ("pushed", PUSHED, vec![type_mismatch; 3]),
        ("no_field", NO_FIELD, vec![unknown]),
        ("answered", ANSWERED, vec![]),
    ] {
        let source = dir.join(format!("{name}.code"));
        fs::write(&source, program).unwrap();
        let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
            .arg("run")
            .arg(&source)
            .env("CODE_RUN", "interpret")
            .output()
            .expect("run it");
        assert_eq!(said(name, &interpreted), wanted, "{name}, interpreted");
        let out = dir.join(name);
        code::compile_file(&source, code::BuildTarget::Exe, &out, false).expect("build it");
        let built = Command::new(&out)
            .current_dir(&dir)
            .output()
            .expect("run what was built");
        assert_eq!(said(name, &built), wanted, "{name}, built");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Three failures nobody takes; one that is not wanted, one that is taken, and
/// one the module that pushed is told of.
const DROPPED: &str = "link \"test_events.so\" as ev\n\
    Fails {} =>\n    return Got { value = 1 + null }\n\
    Tells {} =>\n    return Exception { source = \"mine\", message = \"no\" }\n\
    Takes { a ∈ Number } =>\n    return Got {}\n\
    Tick { value } =>\n    return Got { value = value.x }\n\
    a = [1, \"one\"][1]\n\
    emit Fails {} to this\n\
    emit Tells {} to this\n\
    emit { _class = \"Takes\", a = a } to this\n\
    emit Fails {} to this get _\n\
    emit Fails {} to this get told\n\
    emit Start { value = 1 } to ev\n\
    assert told is Exception\n";

const DROPPED_SAID: &str = "\
warning: dropped.code:3:5: cannot apply '+' to a number and a null; nobody took the answer
warning: mine: no; nobody took the answer
warning: handler 'Takes' takes 'a' ∈ Number, and the string it is given is not one; nobody took the answer
";

#[test]
fn a_failure_nobody_took_is_said() {
    let dir = folder("dropped");
    fs::copy(modules::build_so("test_events"), dir.join("test_events.so"))
        .expect("place test_events");
    let source = dir.join("dropped.code");
    fs::write(&source, DROPPED).unwrap();
    let out = dir.join("dropped");
    code::compile_file(&source, code::BuildTarget::Exe, &out, false).expect("build it");
    let mut interpreted = Command::new(env!("CARGO_BIN_EXE_code"));
    interpreted
        .args(["run", "dropped.code"])
        .env("CODE_RUN", "interpret");
    for (how, mut command) in [("interpreted", interpreted), ("built", Command::new(&out))] {
        let ran = command.current_dir(&dir).output().expect("run it");
        assert!(ran.status.success(), "{how}: {ran:?}");
        let said = String::from_utf8_lossy(&ran.stderr).replace(&format!("{}/", dir.display()), "");
        assert_eq!(said, DROPPED_SAID, "{how}");
    }
    let _ = fs::remove_dir_all(&dir);
}

const PAGE: &str = "heard = 0\n\
    Live { checked ∈ Boolean } =>\n    heard += 1\n    return Heard {}\n\
    Fails {} =>\n    return Got { value = 1 + null }\n\
    Both {} =>\n    emit Fails {} to this\n    emit Fails {} to this get _\n    return Heard {}\n\
    Count {} =>\n    return Counted { value = heard }\n\
    emit Fails {} to this\n";

const PROBE: &str = r#"
import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";
const warned = [];
console.warn = (text) => warned.push(text);
const host = createHost({});
const { instance } = await WebAssembly.instantiate(readFileSync("./page.wasm"), { env: host.env });
host.start(instance);
host.fire({ _class: "Live", checked: true });
host.fire({ _class: "Nobody" });
host.fire({ _class: "Live", checked: true, value: "on" });
host.fire({ _class: "Live", checked: "yes" });
host.fire({ _class: "Live", checked: false });
host.fire({ _class: "Fails" });
host.fire({ _class: "Both" });
host.ask({ _class: "Both" });
host.ask({ _class: "Fails" });
console.log([host.ask({ _class: "Count" }).value, ...warned].join("\n"));
"#;

#[test]
fn what_a_page_fired_and_was_not_taken_is_said() {
    let present = |tool: &str| Command::new(tool).arg("--version").output().is_ok();
    if !present("node") || !present("clang") {
        eprintln!("skipped: needs node and clang");
        return;
    }
    let dir = folder("page");
    let source = dir.join("page.code");
    fs::write(&source, PAGE).unwrap();
    code::compile_file(
        &source,
        code::BuildTarget::Wasm,
        &dir.join("page.wasm"),
        false,
    )
    .expect("build the page");
    fs::write(dir.join("probe.mjs"), PROBE).unwrap();
    let ran = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run the probe under node");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let failed = "page.code:6:5: cannot apply '+' to a number and a null; nobody took the answer";
    let wanted = [
        failed,
        "handler 'Live' takes no field 'value'; what was sent is lost",
        "handler 'Live' takes 'checked' ∈ Boolean, and the string it is given is not one; what \
         was sent is lost",
        failed,
        failed,
        failed,
    ];
    let mut said = String::from("2\n");
    for line in wanted {
        said += &format!("[code] {line}\n");
    }
    assert_eq!(String::from_utf8_lossy(&ran.stdout), said);
    let _ = fs::remove_dir_all(&dir);
}
