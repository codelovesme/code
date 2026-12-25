// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! `interpreter` and `syntax` in a page: a program built for the browser
//! loads another one from its source, furnishes what it links, and hears what
//! it printed. The machine's side is `tests/interpreter_host.code`; what is
//! held here is that the same two modules answer the same in a page, that the
//! page's clock reaches the loaded program, and that a program that calls
//! itself for ever is an answer rather than the end of the page.
//!
//! Skipped where the wasm toolchain or Node is missing.

#![cfg(feature = "llvm")]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::Path;
use std::process::Command;

const BASE: &str = r##"
link "interpreter.a" as programs
link "syntax.a" as syntax

printed = []

Offer { app, name } =>
    if name = "console", return Offered {}
    return Refused {}

Module { app, name, particle } =>
    printed += [particle.value]
    return PrintResult { value = 1 }

Run { source } =>
    printed = []
    emit Load { source = source, name = "source", host = true } to programs get loaded
    if loaded is Exception, return Ran { said = printed, error = loaded.message, stage = loaded.stage }
    emit Unload { id = loaded.id } to programs
    return Ran { said = printed, error = null, stage = null }

Colour { source } =>
    emit Highlight { source = source } to syntax get coloured
    return coloured
"##;

const DRIVER: &str = r##"
import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";
const host = createHost({ doc: null });
const { instance } = await WebAssembly.instantiate(readFileSync("./base.wasm"), { env: host.env });
host.start(instance);
const run = (source) => host.ask({ _class: "Run", source });
const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    console.error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`);
    process.exit(1);
  }
};
const says = (what, ran, part, stage) => {
  if (!ran.error?.includes(part) || ran.stage !== stage) {
    console.error(`${what}: ${JSON.stringify(ran)}`);
    process.exit(1);
  }
};

const hello = 'link "console" as out\nemit Print { value = "hello" } to out\nemit Print { value = 1 / 8 } to out\n';
check("a program's prints did not reach its base", run(hello), { _class: "Ran", said: ["hello", 0.125], error: null, stage: null });

const before = Math.floor(Date.now() / 1000);
const [now, offset] = run('link "console" as out\nemit Timestamp to core get t\nemit TimezoneOffset to core get z\nemit Print { value = t.value } to out\nemit Print { value = z.value } to out\n').said;
check("the page's clock did not reach the program", now >= before && now <= before + 5, true);
check("the page's offset did not reach the program", offset, -new Date().getTimezoneOffset() + 0);

says("a file was linked", run('link "fs.so" as files\n'), "has no files", "source");
says("a module the base does not offer was linked", run('link "secrets" as s\n'), "does not offer", "binding");
says("a proven mistake was not refused first", run('x = missing + 1\n'), "missing", "source");
says("a failure at the top was not an answer", run('link "console" as out\nemit Print { value = 1 } to out\nassert 1 = 2\n'), "assert", "activation");

// Over and over: neither the depth nor the memory of one run is left behind.
for (let i = 0; i < 20; i++) {
  says("a program that never ends its calls was not stopped",
    run("Again {} =>\n    emit Again {} to this get more\n    return more\n\nemit Again {} to this get end\nassert end is not Exception\n"),
    "assert", "activation");
}
check("the page did not go on after it", run(hello).said, ["hello", 0.125]);

check("a line was not coloured as the lexer reads it",
  host.ask({ _class: "Colour", source: 'if x, emit Go {} to this' }).lines[0].map((s) => s.kind),
  ["keyword", "variable", "keyword", "class", "keyword", "keyword"]);
"##;

fn answers(name: &str, arg: &str) -> bool {
    Command::new(name)
        .arg(arg)
        .output()
        .is_ok_and(|o| o.status.success())
}

fn wasm_target_installed() -> bool {
    Command::new("rustc")
        .args([
            "--print",
            "target-libdir",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .output()
        .is_ok_and(|o| {
            o.status.success() && Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir()
        })
}

#[test]
fn a_page_runs_a_program_it_was_given() {
    if !answers("node", "--version") || !answers("clang", "--version") || !wasm_target_installed() {
        eprintln!("skipped: needs node, clang and the wasm32-unknown-unknown target");
        return;
    }
    let dir = std::env::temp_dir().join(format!("code-interpreter-page-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test's directory");
    for module in ["interpreter", "syntax"] {
        fs::copy(
            modules::build_wasm32_a(module),
            dir.join(format!("{module}.a")),
        )
        .expect("stage the module");
    }
    fs::write(dir.join("base.code"), BASE).expect("write the base");
    fs::write(dir.join("driver.mjs"), DRIVER).expect("write the driver");

    let built = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["build", "--target", "wasm", "base.code", "-o", "base.wasm"])
        .current_dir(&dir)
        .output()
        .expect("run code build");
    assert!(
        built.status.success(),
        "the base did not build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new("node")
        .arg("driver.mjs")
        .current_dir(&dir)
        .output()
        .expect("run the driver under node");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
