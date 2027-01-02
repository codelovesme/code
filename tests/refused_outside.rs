// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
#![cfg(feature = "llvm")]
//! What a module or a page sends on its own and the program's handler fails on,
//! or does not take, goes to the program's `Exception … =>`: nobody waits for an
//! answer. The program goes on.

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const PUSHED: &str = "Tick { value ∈ String } =>\n    return Ack {}\n";

const NO_FIELD: &str = "Tick {} =>\n    return Ack {}\n";

/// A failure of the handler's own making is one like any other. No emit sent the
/// tick, so there is no place to give it.
const ANSWERED: &str = "Tick { value ∈ Number } =>\n    return Exception { message = \"no\" }\n";

/// The program around one of them, which keeps what its `Exception … =>` is
/// given. `test_timer` pushes `Tick { value }` from a thread of its own and
/// waits for no answer.
fn hearing(tick: &str, pushed: usize, wanted: &str) -> String {
    format!(
        "link \"test_timer.so\" as timer\nn = 0\nheard = []\n\
         Exception {{ message ∈ String, handler ∈ String ∪ Null, … }} =>\n    \
             n += 1\n    heard += \"$handler: $message\"\n    return Done\n\n{tick}\n{}\
         assert heard = [{wanted}]\n",
        until(pushed)
    )
}

/// Starts the ticks, and goes on once `n` of them were heard.
fn until(n: usize) -> String {
    format!(
        "send Start {{ value = {n} }} to timer\nsend Timestamp to core get from\n\
         loop\n    if n = {n}, break\n    send Timestamp to core get now\n    \
             assert now.value < from.value + 30\n"
    )
}

/// Nobody there to take it, and nobody testing: nothing is said.
fn lost() -> String {
    format!(
        "link \"test_timer.so\" as timer\nn = 0\n\
         Tick {{ value ∈ Number }} =>\n    n += 1\n    return Half {{ x = 1 / 0 }}\n\n{}",
        until(2)
    )
}

/// `test_events` waits for the answers to its three ticks, so it is the one
/// that hears of a failure, and not the program.
const WAITED: &str = "link \"test_events.so\" as ev\nheard = []\n\
    Exception { … } =>\n    heard += \"told\"\n    return Done\n\n\
    Tick { value ∈ String } =>\n    return Ack {}\n\n\
    send Start { value = 3 } to ev\nassert heard = []\n";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-outside-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the test's directory");
    dir
}

fn went_on(what: &str, ran: &Output) {
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{what}: {err}");
    assert_eq!(err, "", "{what}");
}

#[test]
fn what_a_module_pushed_and_was_not_taken_goes_to_the_program() {
    let dir = folder("module");
    for stem in ["test_events", "test_timer"] {
        modules::place(modules::build_so(stem), dir.join(format!("{stem}.so"))).expect("place it");
    }
    let mismatch = "\"Tick: handler 'Tick' takes 'value' ∈ String, and the number it is given is \
                    not one\"";
    let unknown = "\"Tick: handler 'Tick' takes no field 'value'\"";
    for (name, program, tested) in [
        (
            "pushed",
            hearing(PUSHED, 3, &[mismatch; 3].join(", ")),
            true,
        ),
        ("no_field", hearing(NO_FIELD, 1, unknown), true),
        ("answered", hearing(ANSWERED, 1, "\"null: no\""), true),
        ("waited", WAITED.to_string(), true),
        ("lost", lost(), false),
    ] {
        let source = dir.join(format!("{name}.code"));
        fs::write(&source, program).unwrap();
        let told = |mut command: Command| {
            if !tested {
                command.env_remove("CODE_TEST");
            }
            command.output().expect("run it")
        };
        let mut interpreted = Command::new(env!("CARGO_BIN_EXE_code"));
        interpreted
            .arg("run")
            .arg(&source)
            .env("CODE_RUN", "interpret");
        went_on(&format!("{name}, interpreted"), &told(interpreted));
        let out = dir.join(name);
        code::compile_file(&source, code::BuildTarget::Exe, &out, false).expect("build it");
        let mut built = Command::new(&out);
        built.current_dir(&dir).env("CODE_CHECK_LEAKS", "1");
        went_on(&format!("{name}, built"), &told(built));
    }
    let _ = fs::remove_dir_all(&dir);
}

const PAGE: &str = "heard = 0\nfailed = []\n\
    Exception { message ∈ String, handler ∈ String ∪ Null, … } =>\n    failed += \"$handler: $message\"\n    return Done\n\n\
    Live { checked ∈ Boolean } =>\n    heard += 1\n    return Heard {}\n\
    Break {} =>\n    return Broken { x = 1 / 0 }\n\
    Count {} =>\n    return Counted { value = heard, failed = failed }\n";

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
host.fire({ _class: "Break" });
host.fire({ _class: "Live", checked: false });
const { value, failed } = host.ask({ _class: "Count" });
// One who asks is answered, and the program is not told.
const asked = host.ask({ _class: "Break" }).message;
console.log([value, ...failed, asked, warned.length].join("\n"));
"#;

#[test]
fn what_a_page_fired_and_was_not_taken_goes_to_the_program() {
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
        "2\nLive: handler 'Live' takes no field 'value'\n\
         Live: handler 'Live' takes 'checked' ∈ Boolean, and the string it is given is not one\n\
         Break: division by zero\ndivision by zero\n0"
    );
    let _ = fs::remove_dir_all(&dir);
}
