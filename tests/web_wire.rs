// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A browser module's question reaches its page half the same whether the
//! runtime writes it as binary or as JSON (`runtime.c`, "The question in
//! binary"; `web/runtime.mjs`, `readWire`).
//!
//! One program asks `canvas` with every kind of value a particle can carry,
//! and once with a text binary does not carry (a raw control character). The page runs it twice: as built,
//! where the page turns binary on, and as a page older than binary would,
//! which never asks for it. What the page half receives, and what the
//! program reads back, must be the same both times.

#![cfg(feature = "llvm")]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-wire-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn tool_exists(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

fn wasm_target_installed() -> bool {
    let sysroot = match Command::new("rustc").args(["--print", "sysroot"]).output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        _ => return false,
    };
    Path::new(&sysroot)
        .join("lib/rustlib/wasm32-unknown-unknown")
        .is_dir()
}

#[test]
fn a_binary_question_reads_as_its_json_would() {
    if !tool_exists("node") || !wasm_target_installed() {
        eprintln!("skipped: needs node and wasm32-unknown-unknown");
        return;
    }
    let dir = temp_dir("parity");
    let from = modules::build_wasm32_a("canvas");
    modules::place(&from, dir.join("canvas.a")).expect("copy canvas.a");
    // `<BELL>` becomes a raw control character inside the text. Binary does
    // not carry one, so that question goes as JSON either way — escaped
    // (`\u0001`) since 2.38, where it once went raw and the page's
    // `JSON.parse` refused it. Both pages must now receive it, and the same.
    let source = r#"
link "canvas.a" as canvas
zero = 0
negative_zero = 0 - zero
negative_zero = -zero
many = []
i = 0
loop
    if i = 20000, break
    many += i / 7
    i += 1
deep = { v = "bottom" }
d = 0
loop
    if d = 30, break
    deep = { inner = deep, at = d, tags = [d, "x"] }
    d += 1
send Keep {
    name = "probe"
    whole = 42
    big = 9007199254740994
    fraction = 0.1
    third = 1 / 3
    tiny = 1 / 3000000000
    negative = -12.5
    negative_zero = negative_zero
    yes = true
    no = false
    nothing = null
    empty = ""
    quoted = "a\"b\\c\nd\te"
    unicode = "çay ☕ 🐟 ğüşıöÇ"
    long_text = "the quick brown fox jumps over the lazy dog, twice: the quick brown fox jumps over the lazy dog"
    "__proto__" = { polluted = true }
    "key with spaces" = 1
    "ünïcode key" = 2
    numbers = [1, 2.5, -3, 0.1]
    mixed = [1, "a", null, true, false, { k = 1 }, [], {}]
    nested = [[1, 2], [3, [4, [5]]], []]
    objects = [{ x = 1, y = 2 }, { x = 3 }]
    empty_list = []
    empty_object = {}
    many = many
    deep = deep
} to canvas get kept
assert kept.ok
send Keep { name = "control", text = "bell:<BELL>:end" } to canvas get control
Status {} =>
    return StatusResult { kept = kept.ok, control = control.ok }
"#;
    fs::write(dir.join("wire.code"), source.replace("<BELL>", "\u{1}")).expect("write the program");
    code::compile_file(
        &dir.join("wire.code"),
        code::BuildTarget::Wasm,
        &dir.join("wire.wasm"),
        false,
    )
    .expect("build the program");
    fs::write(
        dir.join("probe.mjs"),
        r#"
import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";

const bytes = readFileSync("./wire.wasm");
// What a page half receives, written so that -0 and a prototype show.
const spell = (value) => JSON.stringify(value, (key, v) => {
  if (Object.is(v, -0)) return "<-0>";
  if (v && typeof v === "object" && !Array.isArray(v)) {
    if (Object.getPrototypeOf(v) !== Object.prototype) return "<prototype changed>";
    if (Object.prototype.hasOwnProperty.call(v, "__proto__")) {
      return { "<own __proto__>": v["__proto__"], ...Object.fromEntries(Object.entries(v).filter(([k]) => k !== "__proto__")) };
    }
  }
  return v;
});

async function run(binary) {
  const seen = [];
  let jsonQuestions = 0;
  const parse = JSON.parse;
  JSON.parse = (text, ...rest) => {
    if (typeof text === "string" && text.includes('"_class":"Keep"')) jsonQuestions++;
    return parse(text, ...rest);
  };
  const host = createHost({
    log: () => {},
    guard: (name, particle) => {
      seen.push(spell(particle));
      return { _class: "CanvasResult", ok: true };
    },
  });
  const { instance } = await WebAssembly.instantiate(bytes, { env: host.env });
  // A page older than binary questions never calls `code_web_wire`.
  const exports = binary
    ? instance.exports
    : Object.fromEntries(Object.entries(instance.exports).filter(([key]) => key !== "code_web_wire"));
  host.start({ exports });
  const status = host.ask({ _class: "Status" });
  JSON.parse = parse;
  return { seen, status: spell(status), jsonQuestions };
}

const binary = await run(true);
const json = await run(false);
const fail = (why) => { console.error(why); process.exit(1); };
if (json.seen.length !== 2) fail(`the JSON page should see both questions, saw ${json.seen.length}`);
if (binary.seen.length !== json.seen.length) fail(`binary saw ${binary.seen.length} questions, JSON ${json.seen.length}`);
for (let i = 0; i < json.seen.length; i++) {
  if (binary.seen[i] !== json.seen[i]) {
    const a = binary.seen[i], b = json.seen[i];
    let at = 0;
    while (at < a.length && a[at] === b[at]) at++;
    fail(`question ${i} differs at ${at}:\n binary ${a.slice(Math.max(0, at - 80), at + 80)}\n json   ${b.slice(Math.max(0, at - 80), at + 80)}`);
  }
}
if (binary.status !== json.status) fail(`the program read back ${binary.status} with binary, ${json.status} with JSON`);
const status = JSON.parse(json.status);
if (!(status.kept === true && status.control === true)) fail(`unexpected status ${json.status}`);
if (!json.seen[1].includes('"text":"bell:\\u0001:end"')) fail(`the control character did not arrive: ${json.seen[1]}`);
if (binary.jsonQuestions !== 1) fail(`with binary on, only the control-character question should go as JSON, ${binary.jsonQuestions} did`);
if (json.jsonQuestions !== 2) fail(`the JSON page should parse both questions, parsed ${json.jsonQuestions}`);
const seen = json.seen[0];
for (const want of ['"negative_zero":0,', '"<own __proto__>"', "çay ☕ 🐟", '"many":[0,0.14285714285714285']) {
  if (!seen.includes(want)) fail(`the question lacks ${want}`);
}
"#,
    )
    .expect("write the probe");
    let output = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run node");
    assert!(
        output.status.success(),
        "binary and JSON questions differ: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
