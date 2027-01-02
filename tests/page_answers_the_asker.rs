// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! In a browser too, what a module says later is for the file that asked it,
//! where several files handle it (`tests/late_answers_to_the_asker.code` is
//! the machine's half).

#![cfg(feature = "llvm")]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::Path;
use std::process::Command;

fn has_browser_tools() -> bool {
    let sysroot = match Command::new("rustc").args(["--print", "sysroot"]).output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        _ => return false,
    };
    Command::new("node").arg("--version").output().is_ok()
        && Path::new(&sysroot)
            .join("lib/rustlib/wasm32-unknown-unknown")
            .is_dir()
}

#[test]
fn a_timer_answers_the_file_that_set_it() {
    if !has_browser_tools() {
        eprintln!("skipped: needs node and wasm32-unknown-unknown");
        return;
    }
    let dir = std::env::temp_dir().join(format!("code-page-asker-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    for module in ["timer", "clipboard"] {
        let from = modules::build_wasm32_a(module);
        modules::place(&from, dir.join(format!("{module}.a"))).expect("copy the module");
    }
    fs::write(
        dir.join("part.code"),
        r#"link "timer.a" as clock
link "clipboard.a" as clipboard

heard = []

Start { by ∈ String } =>
    send Delay { ms = 1, then = Rang { by = by } } to clock
    send Delay { ms = 1, then = "Plain" } to clock
    send Copy { text = by } to clipboard
    return Done

Rang { by ∈ String } =>
    heard += by
    return Done

Plain =>
    heard += "plain"
    return Done

CopyFailed { reason ∈ String } =>
    heard += reason
    return Done

Heard => return Heard { heard = heard }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.code"),
        r#"link "timer.a" as clock
link "part.code" as one
link new "part.code" as two

heard = []

Rang { by ∈ String } =>
    heard += by
    return Done

CopyFailed { reason ∈ String } =>
    heard += reason
    return Done

Read =>
    send Heard to one get first
    send Heard to two get second
    return Read { main = heard, one = first.heard, two = second.heard }

send Start { by = "one" } to one
send Start { by = "two" } to two
send Delay { ms = 1, then = Rang { by = "main" } } to clock
"#,
    )
    .unwrap();
    fs::write(
        dir.join("probe.mjs"),
        r#"
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createHost} from './host.mjs';
Object.defineProperty(globalThis, 'navigator', {configurable: true, value: {
  clipboard: {writeText: (text) => Promise.reject(new Error(`no ${text}`))},
}});
const page = await WebAssembly.compile(readFileSync(new URL('./main.wasm', import.meta.url)));
const host = createHost();
assert.equal(host.start(await WebAssembly.instantiate(page, {env: host.env})), 0);
await new Promise((next) => setTimeout(next, 60));
assert.deepEqual(host.ask({_class: 'Read'}), {
  _class: 'Read', main: ['main'],
  one: ['no one', 'one', 'plain'], two: ['no two', 'two', 'plain'],
});
// What the page says by itself is for everyone.
host.fire({_class: 'Rang', by: 'page'});
const all = host.ask({_class: 'Read'});
assert.deepEqual([all.main.at(-1), all.one.at(-1), all.two.at(-1)], ['page', 'page', 'page']);
"#,
    )
    .unwrap();
    for release in [false, true] {
        code::compile_file(
            &dir.join("main.code"),
            code::BuildTarget::Wasm,
            &dir.join("main.wasm"),
            release,
        )
        .expect("build the page");
        let probe = Command::new("node").arg(dir.join("probe.mjs")).output();
        let probe = probe.expect("run node");
        assert!(
            probe.status.success(),
            "{}{}",
            String::from_utf8_lossy(&probe.stdout),
            String::from_utf8_lossy(&probe.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
