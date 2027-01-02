// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What an editor in a page needs of `dom` and `router`: keys a node takes
//! for itself, text typed at the caret, what stands before it, what is
//! already on the page, and an address replaced rather than followed. Run
//! under node against a document of the test's own.

use std::fs;
use std::path::Path;
use std::process::Command;

const PROBE: &str = r##"
import { readFileSync } from "node:fs";
const half = (name) => new Function("return (" + readFileSync(`${process.argv[2]}/${name}/page.mjs`, "utf8") + ")")();
class El {
  constructor(tag) { Object.assign(this, { tagName: tag.toUpperCase(), nodeType: 1, children: [], parentNode: null, attrs: {}, listeners: {}, value: "" }); }
  addEventListener(name, fn) { (this.listeners[name] ||= []).push(fn); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  removeAttribute(k) { delete this.attrs[k]; }
  hasAttribute(k) { return k in this.attrs; }
  getAttribute(k) { return this.attrs[k]; }
  appendChild(c) { c.parentNode = this; this.children.push(c); return c; }
  replaceChildren(c) { this.children = []; this.appendChild(c); }
  focus() { doc.activeElement = this; }
  contains() { return false; }
  querySelector() { return null; }
  setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
  setRangeText(t, a, b) { this.value = this.value.slice(0, a) + t + this.value.slice(b); this.selectionStart = this.selectionEnd = a + t.length; }
  dispatchEvent(e) { this.send(e.type, {}); }
  send(name, e) { let stopped = false; for (const fn of this.listeners[name] || []) fn({ target: this, preventDefault() { stopped = true; }, stopPropagation() {}, ...e }); return stopped; }
}
const body = new El("body");
let box;
const doc = {
  createElement: (t) => new El(t), createTextNode: (s) => ({ nodeType: 3, nodeValue: s }), body, head: body, getElementById: () => null, activeElement: null,
  querySelector: (sel) => ({ body, "#box": box, "#data": { textContent: '{"a":1}' } })[sel] ?? null,
};
const fired = [];
const [, dom] = half("dom")({ doc, fire: (p) => fired.push(p), asking() { return this.fire; } });
const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) throw new Error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`);
};
const heard = () => fired.splice(0);

dom({ _class: "Render", tree: { tag: "div", children: [
  { tag: "textarea", caret: true, attrs: { value: "first" }, on: { input: "Typed" },
    keys: { Escape: "Leave", "mod+Enter": { _class: "Run", from: "keys" }, Tab: "Indent", "ctrl++": "Bigger", "?": "Help", nothing: 5 } },
  { tag: "input", attrs: { type: "checkbox" }, on: { change: "Ticked" } },
  { tag: "details", on: { toggle: "Opened" } },
] } });
let tick, section;
[box, tick, section] = body.children[0].children;
check("a text area did not start with its value", box.value, "first");

const press = (key, held = {}) => [box.send("keydown", { key, ...held }), heard()];
check("a key was not taken", press("Escape"), [true, [{ _class: "Leave" }]]);
check("Ctrl was not `mod`", press("Enter", { ctrlKey: true }), [true, [{ _class: "Run", from: "keys" }]]);
check("Command was not `mod`", press("Enter", { metaKey: true }), [true, [{ _class: "Run", from: "keys" }]]);
check("a plain Enter was taken", press("Enter"), [false, []]);
check("Shift+Tab was taken with Tab", press("Tab", { shiftKey: true }), [false, []]);
check("Tab was not taken", press("Tab"), [true, [{ _class: "Indent" }]]);
check("a plus is not a key", press("+", { ctrlKey: true }), [true, [{ _class: "Bigger" }]]);
check("a sign typed with Shift was not itself", press("?", { shiftKey: true }), [true, [{ _class: "Help" }]]);
check("a letter was taken", press("a"), [false, []]);

box.value = "x = 1\n🙂 a !="; box.setSelectionRange(box.value.length, box.value.length);
box.send("input", { inputType: "insertText" });
check("what stands before the caret was not said", heard(), [{ _class: "Typed", value: "x = 1\n🙂 a !=", before: "🙂 a !=" }]);
box.send("input", { inputType: "deleteContentBackward" });
check("a deletion said what stands before the caret", heard(), [{ _class: "Typed", value: "x = 1\n🙂 a !=" }]);

check("text was not typed", dom({ _class: "Type", into: "#box", text: "≠", replace: 2 }), { _class: "TypeResult", ok: true });
check("the typed text is not in its place", [box.value, box.selectionStart], ["x = 1\n🙂 a ≠", 12]);
check("the box did not say what was typed into it", heard(), [{ _class: "Typed", value: "x = 1\n🙂 a ≠" }]);
box.setSelectionRange(8, 8);
dom({ _class: "Type", into: "#box", text: "-", replace: 1 });
check("a character of two units was cut in half", box.value, "x = 1\n- a ≠");
heard();
check("typing nowhere claimed success", dom({ _class: "Type", into: "#gone", text: "a" }), { _class: "TypeResult", ok: false });

tick.checked = true; tick.value = "on"; tick.send("change", {});
section.open = false; section.send("toggle", {});
check("a box or a section did not say its state", heard(), [{ _class: "Ticked", checked: true }, { _class: "Opened", open: false }]);

check("the page's data was not read", dom({ _class: "Read", from: "#data" }), { _class: "ReadResult", text: '{"a":1}' });
check("missing data was not null", dom({ _class: "Read", from: "#none" }), { _class: "ReadResult", text: null });
check("selecting without a selection claimed success", dom({ _class: "Select", from: "#data" }), { _class: "SelectResult", ok: false });

// The address.
let written = [];
globalThis.location = { origin: "http://h", protocol: "http:", hostname: "h", port: "", pathname: "/p", search: "?a=1", hash: "#src=x" };
Object.defineProperty(globalThis, "history", { value: { replaceState: (_, __, to) => written.push(to) }, configurable: true });
const go = (ctx, more) => half("router")(ctx)[1]({ _class: "Navigate", path: "editor", replace: true, ...more });
check("the query is not in Where", half("router")({})[1]({ _class: "Where" }).search, "?a=1");
check("replacing did not succeed", go({}), { _class: "NavigateResult", ok: true });
go({}, { search: "" });
go({}, { mode: "path", search: "?b" });
check("the address was not replaced", written, ["/p?a=1#editor", "/p#editor", "/editor?b"]);
const guest = [];
go({ address: { write: (path) => { guest.push(path); return true; } } });
check("an application inside another changed the page's address", [written.length, guest], [3, ["editor"]]);
"##;

#[test]
fn an_editor_in_a_page_has_its_keys_its_caret_and_its_address() {
    let node = Command::new("node").arg("--version").output();
    if !node.is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: needs node");
        return;
    }
    let dir = std::env::temp_dir().join(format!("code-dom-editing-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the probe's directory");
    let probe = dir.join("probe.mjs");
    fs::write(&probe, PROBE).expect("write the probe");
    let ran = Command::new("node")
        .arg(&probe)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/modules"))
        .output()
        .expect("run the probe under node");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
