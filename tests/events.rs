// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `emit` where a program is not its own: in a page, whose jobs come from
//! outside, and in a library, which has no loop of its own. What it does in a
//! program is `tests/events*.code`.
#![cfg(all(feature = "llvm", feature = "native-modules"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-events-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test directory");
    dir
}

fn succeeded(what: &str, output: &Output) {
    let say = String::from_utf8_lossy;
    let (out, err) = (say(&output.stdout), say(&output.stderr));
    assert!(output.status.success(), "{what}: {out}\n{err}");
}

/// What a page asks or tells is a job: its events are heard when it is done,
/// and before the page goes on. What it tells is heard by every handler.
#[test]
fn a_page_hears_events_after_each_job() {
    let dir = temp_dir("page");
    fs::write(
        dir.join("part.code"),
        "Clicked { on ∈ String } =>\n    emit Note { by = \"part $on\" } to base\n    \
         return Done\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.code"),
        r#"link "part.code"

notes = []

Note { by ∈ String } =>
    notes += by
    return Done

Clicked { on ∈ String } =>
    emit Note { by = "after $on" }
    notes += "main $on"
    return Done

Notes =>
    emit Note { by = "asked" }
    return Read { notes = notes }

emit Note { by = "start" }
notes += "top"
"#,
    )
    .unwrap();
    fs::write(
        dir.join("probe.mjs"),
        r#"
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createHost} from './host.mjs';
const page = await WebAssembly.compile(readFileSync(new URL('./main.wasm', import.meta.url)));
const host = createHost();
assert.equal(host.start(await WebAssembly.instantiate(page, {env: host.env})), 0);
assert.deepEqual(host.ask({_class: 'Notes'}).notes, ['top', 'start']);
host.fire({_class: 'Clicked', on: 'a'});
assert.deepEqual(host.ask({_class: 'Notes'}).notes,
    ['top', 'start', 'asked', 'main a', 'part a', 'after a']);
"#,
    )
    .unwrap();
    for release in [false, true] {
        let wasm = dir.join("main.wasm");
        code::compile_file(
            &dir.join("main.code"),
            code::BuildTarget::Wasm,
            &wasm,
            release,
        )
        .expect("build the page");
        let probe = Command::new("node").arg(dir.join("probe.mjs")).output();
        succeeded("the page", &probe.expect("Node is required for this test"));
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A library's events are heard when the program that called it hands
/// messages out, however it was linked.
#[test]
fn a_library_hears_its_events() {
    let dir = temp_dir("library");
    let library = dir.join("lib.code");
    fs::write(
        &library,
        "seen = 0\n\nWork =>\n    emit Worked\n    return Answer { seen = seen }\n\n\
         Worked =>\n    seen += 1\n    return Done\n\n\
         Count =>\n    return Answer { seen = seen }\n",
    )
    .unwrap();
    let build = |target, name: &str| {
        code::compile_file(&library, target, &dir.join(name), false).expect("build the library");
    };
    build(code::BuildTarget::Shared, "lib.so");
    build(code::BuildTarget::Static, "lib.a");

    let linked = |name: &str| {
        format!(
            "link \"{name}\" as lib\n\nsend Work to lib get first\nassert first.seen = 0\n\
             send Count to lib get then\nassert then.seen = 1\n"
        )
    };
    fs::write(dir.join("shared.code"), linked("lib.so")).unwrap();
    fs::write(dir.join("static.code"), linked("lib.a")).unwrap();
    fs::write(
        dir.join("held.code"),
        r#"Open =>
    link "./lib.so" as lib
    send Work to lib get first
    return Opened { lib = lib, seen = first.seen }

Tell { lib ∈ Any } =>
    emit Work to lib
    return Done

send Open to this get held
assert held.seen = 0
lib = held.lib
send Count to lib get then
assert then.seen = 1
send Tell { lib = lib } to this
emit Last

Last =>
    send Count to lib get end
    assert end.seen = 1
    emit Later
    return Done

Later =>
    send Count to lib get end
    assert end.seen = 2
    return Done
"#,
    )
    .unwrap();

    // Closed before its event is heard: a failure, and the rest go on.
    fs::write(
        dir.join("closed.code"),
        r#"seen = []

Exception { message ∈ String, … } =>
    seen += message
    return Done

Go =>
    link "./lib.so" as lib
    emit Work to lib
    emit After
    unlink lib
    return Done

After =>
    assert seen = ["this module has been unlinked"]
    return Done

send Go to this
"#,
    )
    .unwrap();

    for name in ["shared", "held", "closed"] {
        interpreted(&dir, name);
        compiled(&dir, name);
    }
    compiled(&dir, "static");
    let _ = fs::remove_dir_all(&dir);
}

fn interpreted(dir: &Path, name: &str) {
    let run = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", &format!("{name}.code")])
        .env("CODE_TEST", "1")
        .env("CODE_RUN", "interpret")
        .current_dir(dir)
        .output();
    succeeded(&format!("{name}, interpreted"), &run.expect("run code"));
}

fn compiled(dir: &Path, name: &str) {
    let program = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let source = dir.join(format!("{name}.code"));
    code::compile_file(&source, code::BuildTarget::Exe, &program, false).expect("build it");
    let run = Command::new(&program)
        .env("CODE_TEST", "1")
        .env("CODE_CHECK_LEAKS", "1")
        .current_dir(dir)
        .output();
    succeeded(&format!("{name}, compiled"), &run.expect("run it"));
}
