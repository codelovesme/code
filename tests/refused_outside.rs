#![cfg(feature = "llvm")]
//! What a module or a page sends on its own and the program's handler does
//! not take is said, on stderr or the page's console: nobody asked for it, so
//! its refusal has no other reader. The program goes on.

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

const PAGE: &str = "heard = 0\n\
    Live { checked ∈ Boolean } =>\n    heard += 1\n    return Heard {}\n\
    Count {} =>\n    return Counted { value = heard }\n";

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
console.log(JSON.stringify([host.ask({ _class: "Count" }).value, warned]));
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
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout).trim(),
        "[2,[\"[code] handler 'Live' takes no field 'value'; what was sent is lost\",\
         \"[code] handler 'Live' takes 'checked' ∈ Boolean, and the string it is given is not one; \
         what was sent is lost\"]]"
    );
    let _ = fs::remove_dir_all(&dir);
}
