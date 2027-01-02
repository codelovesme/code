// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
#![cfg(feature = "llvm")]
//! The website's playground, `site/playground.code`: built for a page from
//! this checkout and run under node against a document of the test's own. The
//! site's checks drive the same program in a browser; they are run by hand,
//! and this stands in every run.
//!
//! Skipped where node, clang or the wasm32 target is missing.

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::process::Command;

const PROBE: &str = r##"
import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";
class El {
  constructor(tag) { Object.assign(this, { tagName: tag.toUpperCase(), nodeType: 1, childNodes: [], parentNode: null, attrs: {}, listeners: {}, value: "" }); }
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
  get textContent() { return this.childNodes.map((c) => c.nodeType === 3 ? c.nodeValue : c.textContent).join(""); }
  addEventListener(name, fn) { (this.listeners[name] ||= []).push(fn); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  removeAttribute(k) { delete this.attrs[k]; }
  hasAttribute(k) { return k in this.attrs; }
  getAttribute(k) { return this.attrs[k] ?? null; }
  removeChild(c) { this.childNodes = this.childNodes.filter((o) => o !== c); c.parentNode = null; return c; }
  insertBefore(c, at) { if (c.parentNode) c.parentNode.removeChild(c); const i = at ? this.childNodes.indexOf(at) : this.childNodes.length; this.childNodes.splice(i, 0, c); c.parentNode = this; return c; }
  appendChild(c) { return this.insertBefore(c, null); }
  replaceChildren(...all) { for (const c of [...this.childNodes]) this.removeChild(c); all.forEach((c) => this.appendChild(c)); }
  contains(o) { for (let n = o; n; n = n.parentNode) if (n === this) return true; return false; }
  focus() { doc.activeElement = this; }
  all() { return [this, ...this.children.flatMap((c) => c.all())]; }
  querySelector(sel) { return sel === "[autofocus]" ? this.all().find((e) => "autofocus" in e.attrs) ?? null : null; }
  querySelectorAll() { return []; }
  send(name, e = {}) { for (const fn of this.listeners[name] || []) fn({ target: this, currentTarget: this, preventDefault() {}, stopPropagation() {}, ...e }); }
}
const text = (value) => ({ nodeType: 3, nodeValue: value, parentNode: null });
const body = new El("body"), parts = {};
for (const id of ["playground", "collection"]) { parts[id] = new El("section"); body.appendChild(parts[id]); }
const data = (value) => ({ textContent: JSON.stringify(value) });
const examples = JSON.parse(readFileSync("./examples.json", "utf8"));
const byId = (id) => body.all().find((e) => e.attrs.id === id) ?? null;
const doc = {
  createElement: (t) => new El(t), createTextNode: text, body, head: body, activeElement: null, addEventListener() {}, getElementById: byId, querySelectorAll: () => [],
  querySelector: (sel) => sel === "#examples-data" ? data(examples) : sel === "#featured-data" ? data([{ ...examples[0], title: "Say hello", output: "hello, world" }])
    : sel === "#playground .badge" ? { textContent: " Browser interpreter · 0 " } : parts[sel.slice(1)] ?? byId(sel.slice(1)),
};
const kept = new Map([["code-playground-src", "link \"console\" as out\nsend Print { value = [1, \"é\"] } to out get said\nsend Print { value = said.value } to out\n"]]);
globalThis.localStorage = { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, String(v)), removeItem: (k) => kept.delete(k) };
const same = (what, got, want) => { if (JSON.stringify(got) !== JSON.stringify(want)) throw new Error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`); };

const host = createHost({ doc });
const { instance } = await WebAssembly.instantiate(readFileSync("./playground.wasm"), { env: host.env });
host.start(instance);
const shown = () => byId("output").textContent;
const type = (value) => { byId("source").value = value; byId("source").send("input"); byId("run").send("click"); };

same("the kept draft did not run", shown(), '[1,"é"]\n7');
same("the source is not under its box", byId("hl").textContent, byId("source").attrs.value + "\n");
byId("reset").send("click");
same("reset did not bring back the example", [shown(), kept.get("code-playground-src")], ["hello, world", examples[0].code]);
type("link \"console\" as out\nsend Print { value = \"before\" } to out\nx = 1 / 0\n");
same("an error did not follow what was printed", shown().split("\n").slice(0, 2), ["before", "error: division by zero"]);
type("link \"fs.so\" as fs\n");
if (!/^error: .*fs/.test(shown())) throw new Error(`a program reached for a file: ${shown()}`);
type("Deep { n ∈ Number } =>\n    if n < 0, return Bottom\n    send Deep { n = n + 1 } to this get r\n    return r\nsend Deep { n = 0 } to this get r\nassert r ∈ Exception\n");
same("endless recursion did not end quietly", shown(), "(no output — a program is silent unless it sends something to a module)");

byId("all-examples").open = true;
byId("all-examples").send("toggle");
const cards = () => byId("ex-grid").children;
same("the collection's first page", [cards().length, byId("example-range").textContent], [12, `1–12 of ${examples.length}`]);
byId("example-search").value = "HELLO_HOME"; byId("example-search").send("input");
same("searching", cards().map((c) => c.attrs["data-example"]), ["hello_home"]);
cards()[0].send("click");
same("a card did not run its example", shown(), "hello, world");
"##;

#[test]
fn the_playground_runs_what_a_reader_writes() {
    let present = |tool: &str| Command::new(tool).arg("--version").output().is_ok();
    if !present("node") || !present("clang") || !wasm_target_installed() {
        eprintln!("skipped: needs node, clang and the wasm32-unknown-unknown target");
        return;
    }
    let dir = std::env::temp_dir().join(format!("code-playground-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the test's directory");
    let site = modules::repo().join("site");
    let program = fs::read_to_string(site.join("playground.code")).expect("read the playground");
    for line in program.lines().filter_map(|l| l.strip_prefix("link \"")) {
        let name = line.split('"').next().unwrap();
        // A program of the site's own, beside this one.
        let beside = site.join(format!("{name}.code"));
        if beside.exists() {
            fs::copy(&beside, dir.join(format!("{name}.code"))).expect("copy a program");
            continue;
        }
        fs::copy(
            modules::build_wasm32_a(name),
            dir.join(format!("{name}-wasm32.a")),
        )
        .expect("copy a module");
    }
    let source = dir.join("playground.code");
    fs::write(&source, program).unwrap();
    code::compile_file(
        &source,
        code::BuildTarget::Wasm,
        &dir.join("playground.wasm"),
        false,
    )
    .expect("build the playground");

    let mut examples = vec![];
    for name in ["hello_home", "hello_console", "value_snapshot"] {
        examples.push((name, site.join(format!("examples/{name}.code"))));
    }
    for name in ["arithmetic", "array", "object", "string", "loop"] {
        for file in fs::read_dir(modules::repo().join("tests")).unwrap() {
            let file = file.unwrap().path();
            let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
            if stem.starts_with(name) && file.extension().is_some_and(|e| e == "code") {
                examples.push((name, file));
            }
        }
    }
    let json: Vec<String> = examples
        .iter()
        .filter(|(_, file)| file.exists())
        .map(|(category, file)| {
            format!(
                "{{\"name\":{:?},\"category\":{category:?},\"title\":\"\",\"description\":\"\",\"code\":{}}}",
                file.file_stem().unwrap().to_string_lossy(),
                quoted(&fs::read_to_string(file).unwrap()),
            )
        })
        .collect();
    fs::write(dir.join("examples.json"), format!("[{}]", json.join(","))).unwrap();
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
    let _ = fs::remove_dir_all(&dir);
}

/// `text` as JSON writes it.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 32 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn wasm_target_installed() -> bool {
    Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .is_ok_and(|o| {
            std::path::Path::new(String::from_utf8_lossy(&o.stdout).trim())
                .join("lib/rustlib/wasm32-unknown-unknown")
                .is_dir()
        })
}
