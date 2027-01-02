// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `guest` — one application running inside another, in a page.
//!
//! The machine's side of hosting is `tests/hosted_app.rs`: a host `link`s a
//! `.so` while it runs, furnishes what it chooses to, and unlinks. This is
//! the same design where there is no dlopen and no thread — a shell fetches
//! another application's `.wasm`, gives it a container to draw in, and stands
//! behind the modules it reaches for.
//!
//! What is held here, end to end and under Node:
//!
//!   - a guest draws **in its container**, and its stylesheet is moved under
//!     it, so two applications on one page cannot restyle each other;
//!   - the host is asked **`Offer` once per module** and **`Module` for every
//!     particle** to one it took — the same two questions, in the same words,
//!     a machine host answers;
//!   - a host that answers **neither** leaves the guest with the page's own
//!     half in a world of its own, which is what saying nothing means on a
//!     machine too;
//!   - `Denied` reaches the guest as an ordinary `Exception` **from the
//!     module it asked**, not as a silence;
//!   - **one instance per name** and one application to a container, and both
//!     come free again when it goes;
//!   - **stopping means stopped**: a delay a guest set before it was let go
//!     fires into nothing, and the container, the stylesheet and the mark on
//!     it are all gone;
//!   - a guest's **storage is the page's**, under the key it asked for, so a
//!     shell that signed in once has signed in for everything it runs;
//!   - a **told** particle whose handler fails is not silence: the answer
//!     nobody is holding reaches the host as an `Exception` particle;
//!   - a guest **let go and started again** gets a clean world, which is the
//!     easy one to get wrong.
//!
//! Skipped where the wasm toolchain or Node is missing — this test is the
//! only place both halves of a browser module meet, so there is nothing left
//! to check without them.

#![cfg(feature = "llvm")]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The shell. It never draws anything itself; the page drives it, the way a
/// reader clicking on an application in a launcher would.
const SHELL: &str = r##"
| A shell: it runs other applications inside itself, and decides what they
| may reach.

link "guest.a" as guest
link "arrays.a" as arrays
link "strings.a" as strings
link "dom.a" as dom
link "storage.a" as store
link "router.a" as router
link "console.a" as out
link "timer.a" as clock

length_offers = 0

| Asked once, the first time a guest reaches for a module. `notes` is not
| mentioned at all, so it keeps its own of everything. arrays and strings
| answer in the guest's own wasm, so their lines here are never reached: the
| test holds that.
Offer { app ∈ String, name ∈ String } =>
    if name = "arrays" or name = "strings"
        length_offers = length_offers + 1
    if app = "mail"
        if name = "arrays", return Offered
        if name = "strings", return Denied
        if name = "storage"
            return Denied { }
        if name = "router"
            return Offered { }
    return Own { }

| Everything sent to a module this host took.
Module { app ∈ String, name ∈ String, particle ∈ Particle } =>
    if name = "arrays", return LengthResult { value = "/length-from-host" }
    return RouteResult { value = "/from-the-host" }

Loaded { app ∈ String } =>
    send Print { value = "loaded $app" } to out
    return Noted

Exception { source ∈ String ∪ Null, message ∈ String, … } =>
    send Print { value = "heard from $source: $message" } to out
    return Heard

Open { app ∈ String, url ∈ String, into ∈ String } =>
    send Load { app = app, url = url, into = into } to guest get r
    return r

Close { app ∈ String } =>
    send Unload { app = app } to guest get r
    return r

Say { app ∈ String, text ∈ String } =>
    send Tell { app = app, particle = Show { text = text } } to guest get r
    return r

Trip { app ∈ String } =>
    send Tell { app = app, particle = Break { } } to guest get r
    return r

ProbeLength { app ∈ String } =>
    send Tell { app = app, particle = ProbeLength } to guest get r
    return r

LengthOffers => return Count { value = length_offers }
"##;

/// The application. Nothing in it knows whether it is the page or is running
/// inside another application — it is built once and run both ways.
const MAIL: &str = r##"
| An ordinary application.

link "arrays.a" as arrays
link "strings.a" as strings

link "dom.a" as dom
link "storage.a" as store
link "router.a" as router
link "console.a" as out
link "timer.a" as clock

ProbeLength =>
    send Length { value = [1, 2, 3] } to arrays get a
    send Length { value = [1, 2, 3] } to arrays get again
    assert a = again
    send Length { value = "é😀é" } to strings get s
    send Length { value = "é😀é" } to strings get again_text
    assert s = again_text
    send Print { value = "array: $a.value, text: $s._class" } to out

| Drawn later, so that letting the guest go in between proves that a stopped
| guest is really stopped.
Later { text ∈ String } =>
    send Render { into = "body", tree = { tag = "p", children = [text] } } to dom get r
    return Drawn { ok = r.ok }

Show { text ∈ String } =>
    if text = "modal"
        send Render {
            into = "body"
            tree = {
                tag = "dialog"
                attrs = { open = "open", "aria-modal" = "true" }
                children = [{ tag = "button" }, { tag = "button" }]
            }
        } to dom get r
        return Shown { }
    send Delay { ms = 30, then = Later { text = text } } to clock get d
    return Shown { }

| A handler whose emit nobody answers. Told, not asked — so the failure
| nobody is holding has to reach the host some other way.
Break { } =>
    send Whatever { } to out get nobody
    return Something { value = nobody.value }

send Set { key = "token", value = "abc" } to store get s
if s ∈ Exception
    send Print { value = "storage: $s.message" } to out

send Route { } to router get where
send Print { value = "route: $where.value" } to out

send Render {
    into = "body"
    styles = { "p" = { color = "red" } }
    tree = { tag = "p", attrs = { class = "hi" }, children = ["hello"] }
} to dom get r
send Print { value = "drew: $r.ok" } to out
"##;

/// The page. A document small enough to read, with only what `dom` and
/// `guest` actually touch — the point of `createHost` taking one rather than
/// reaching for `globalThis.document`.
const PROBE: &str = r##"
import { readFileSync } from "node:fs";
import { createHost } from "./shell/host.mjs";

const node = (tag) => ({
  tag, attrs: {}, children: [], listeners: {}, text: "",
  setAttribute(k, v) { this.attrs[k] = String(v); },
  removeAttribute(k) { delete this.attrs[k]; },
  hasAttribute(k) { return k in this.attrs; },
  getAttribute(k) { return this.attrs[k] ?? null; },
  get id() { return this.attrs.id ?? ""; },
  set id(v) { this.attrs.id = String(v); },
  addEventListener(name, fn) { (this.listeners[name] ||= []).push(fn); },
  appendChild(child) { this.children.push(child); child.parent = this; return child; },
  replaceChildren(...kids) { for (const k of kids) k.parent = this; this.children = kids; },
  remove() {
    if (!this.parent) return;
    this.parent.children = this.parent.children.filter((c) => c !== this);
    this.parent = null;
  },
  contains(other) {
    for (let current = other; current; current = current.parent) if (current === this) return true;
    return false;
  },
  focus() { doc.activeElement = this; this.focused = true; },
  get textContent() { return this.text; },
  set textContent(t) { this.text = String(t); },
  every() { return this.children.flatMap((c) => (c.every ? [c, ...c.every()] : [c])); },
  matches(sel) {
    if (sel.startsWith("#")) return this.attrs.id === sel.slice(1);
    if (sel === 'dialog[aria-modal="true"][open]') return this.tag === "dialog" && this.attrs["aria-modal"] === "true" && "open" in this.attrs;
    if (sel === 'button, input, textarea, select, a[href], [tabindex]:not([tabindex="-1"])') return ["button", "input", "textarea", "select"].includes(this.tag);
    if (sel.startsWith("[")) return sel.slice(1, sel.indexOf("]")).split("=")[0] in this.attrs;
    return this.tag === sel;
  },
  querySelectorAll(sel) { return this.every().filter((c) => c.matches && c.matches(sel)); },
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null; },
});

const body = node("body");
const head = node("head");
const panel = node("div");
panel.setAttribute("id", "panel");
const side = node("div");
side.setAttribute("id", "side");
const spare = node("div");
spare.setAttribute("id", "spare");
body.appendChild(panel);
body.appendChild(side);
body.appendChild(spare);
let doc;
const documentListeners = {};
doc = {
  head, body,
  createElement: (tag) => node(tag),
  createTextNode: (text) => ({ text, every: () => [] }),
  getElementById: (id) => body.querySelector("#" + id),
  querySelector: (sel) => (sel === "body" ? body : body.querySelector(sel)),
  querySelectorAll: (sel) => body.querySelectorAll(sel),
  activeElement: null,
  addEventListener: (name, fn) => (documentListeners[name] ||= []).push(fn),
  removeEventListener: (name, fn) => {
    documentListeners[name] = (documentListeners[name] || []).filter((one) => one !== fn);
  },
};

// One store for the whole origin, which is what a browser gives a page — and
// what the shell and everything it runs share.
const kept = new Map();
const store = {
  getItem: (k) => (kept.has(k) ? kept.get(k) : null),
  setItem: (k, v) => kept.set(k, String(v)),
  removeItem: (k) => kept.delete(k),
};

// A page with one file to serve.
globalThis.fetch = async (url) =>
  url === "mail.wasm"
    ? { ok: true, status: 200, arrayBuffer: async () => readFileSync("./mail/mail.wasm") }
    : { ok: false, status: 404 };

const lines = [];
const host = createHost({ doc, store, log: (s) => lines.push(s) });
const { instance } = await WebAssembly.instantiate(readFileSync("./shell/shell.wasm"), { env: host.env });
if (host.start(instance) !== 0) throw new Error("the shell did not start");

const settle = (ms = 40) => new Promise((r) => setTimeout(r, ms));
const drawn = (where) => where.children.map((c) => (c.children ?? []).map((t) => t.text).join("")).join("|");
const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    throw new Error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`);
  }
};

check("a guest was not accepted",
  host.ask({ _class: "Open", app: "mail", url: "mail.wasm", into: "#panel" }),
  { _class: "LoadResult", ok: true, reason: null });
await settle();

check("the guest did not draw where it was put", drawn(panel), "hello");
check("the guest's sheet was not moved under its container",
  head.children.map((c) => c.text),
  ['[data-code-guest="mail"] p {\n  color: red;\n}']);
check("what the guest reached did not go the way the host said", lines, [
  "mail: storage: 'storage' is not offered to 'mail' here",
  "mail: route: /from-the-host",
  "mail: drew: true",
  "loaded mail",
]);

lines.length = 0;
host.ask({ _class: 'ProbeLength', app: 'mail' });
await settle();
// arrays and strings answer in the guest's own wasm (2.38): the host's
// Offered and Denied above never reach them, and it is never even asked.
check('a pure module went to the host', lines,
  ['mail: array: 3, text: LengthResult']);
check('the host was asked about a pure module',
  host.ask({ _class: 'LengthOffers' }).value, 0);

check("a second copy of the same guest was not refused",
  host.ask({ _class: "Open", app: "mail", url: "mail.wasm", into: "#panel" }),
  { _class: "LoadResult", ok: false, reason: "'mail' is already running" });

check("a second application in one container was not refused",
  host.ask({ _class: "Open", app: "other", url: "mail.wasm", into: "#panel" }),
  { _class: "LoadResult", ok: false, reason: "'#panel' is already running 'mail'" });

// The same application under a name the host says nothing about: it keeps
// its own of everything, in a container of its own.
lines.length = 0;
check("a guest the host has no opinion about was not accepted",
  host.ask({ _class: "Open", app: "notes", url: "mail.wasm", into: "#side" }),
  { _class: "LoadResult", ok: true, reason: null });
await settle();
check("a guest the host said nothing about did not get its own", lines, [
  "notes: route: /",
  "notes: drew: true",
  "loaded notes",
]);
lines.length = 0;
host.ask({ _class: 'ProbeLength', app: 'notes' });
await settle();
check('unoffered Length did not use its own modules', lines,
  ['notes: array: 3, text: LengthResult']);
check('the host was asked about a pure module for a second guest',
  host.ask({ _class: 'LengthOffers' }).value, 0);
check("two guests did not draw in two containers", [drawn(panel), drawn(side)], ["hello", "hello"]);
// Under the key it asked for, in the store the shell reads: a guest is not
// kept apart from what a shell signed in with, any more than it would be
// running alone on the same origin.
check("a guest did not write into the page's own store", [...kept], [["token", "abc"]]);
check("a second guest's sheet did not come with it", head.children.length, 2);

lines.length = 0;
check("a guest that cannot be fetched was not accepted first",
  host.ask({ _class: "Open", app: "nope", url: "gone.wasm", into: "#spare" }),
  { _class: "LoadResult", ok: true, reason: null });
await settle();
check("the host was not told the guest never arrived", lines,
  ["heard from guest: cannot run 'nope': 'gone.wasm' answered 404"]);

check("the host could not say anything to its guest",
  host.ask({ _class: "Say", app: "mail", text: "second" }),
  { _class: "TellResult", ok: true });
await settle();
check("what the host said did not reach the guest's handlers", drawn(panel), "second");

// A guest's document listener is delegated through the shell and scoped back
// to its own panel. The modal focus trap therefore works while another guest
// is mounted beside it, without receiving that other guest's key events.
check("the guest could not draw a modal",
  host.ask({ _class: "Say", app: "mail", text: "modal" }),
  { _class: "TellResult", ok: true });
await settle();
const modal = panel.querySelector('dialog[aria-modal="true"][open]');
const modalControls = modal.querySelectorAll('button, input, textarea, select, a[href], [tabindex]:not([tabindex="-1"])');
modalControls[1].focus();
let tabPrevented = false;
for (const listener of documentListeners.keydown || []) {
  listener({ target: modalControls[1], key: "Tab", shiftKey: false, preventDefault: () => { tabPrevented = true; } });
}
check("a hosted modal did not trap Tab", tabPrevented, true);
check("a hosted modal did not wrap focus to its first control", doc.activeElement === modalControls[0], true);

lines.length = 0;
check("the host could not tell its guest to trip",
  host.ask({ _class: "Trip", app: "mail" }),
  { _class: "TellResult", ok: true });
await settle();
check("a guest's handler failed and nobody heard", lines,
  ["heard from core: 'Whatever' got no answer from out"]);

// Told, and let go before the delay it set has elapsed.
host.ask({ _class: "Say", app: "mail", text: "third" });
await settle(5);
check("the guest was not let go",
  host.ask({ _class: "Close", app: "mail" }),
  { _class: "UnloadResult", ok: true });
await settle();
check("a stopped guest still drew", drawn(panel), "");
check("a stopped guest left its sheet behind", head.children.length, 1);
check("a stopped guest left its mark on the container", panel.attrs, { id: "panel" });
check("something could still be said to a guest that is gone",
  host.ask({ _class: "Say", app: "mail", text: "fourth" }),
  { _class: "TellResult", ok: false });

lines.length = 0;
check("the name did not come free again",
  host.ask({ _class: "Open", app: "mail", url: "mail.wasm", into: "#panel" }),
  { _class: "LoadResult", ok: true, reason: null });
await settle();
check("the second life did not start clean", drawn(panel), "hello");
check("the second life did not say what the first did", lines, [
  "mail: storage: 'storage' is not offered to 'mail' here",
  "mail: route: /from-the-host",
  "mail: drew: true",
  "loaded mail",
]);
"##;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-guest-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn tool_exists(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

/// Whether this toolchain can build for the browser at all. Asked of the
/// sysroot rather than of `rustup`, which is not always the thing that
/// installed the target.
fn wasm_target_installed() -> bool {
    let sysroot = match Command::new("rustc").args(["--print", "sysroot"]).output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        _ => return false,
    };
    Path::new(&sysroot)
        .join("lib/rustlib/wasm32-unknown-unknown")
        .is_dir()
}

/// Builds one first-party module's browser half into `dir` as `<name>.a`.
///
/// A `cdylib` is a whole module and fails to link on the very imports an
/// archive is supposed to leave open, so the crate type is asked for on the
/// command line — the same line the release workflow runs.
fn archive(dir: &Path, module: &str) {
    let from = modules::build_wasm32_a(module);
    modules::place(&from, dir.join(format!("{module}.a")))
        .unwrap_or_else(|e| panic!("copy {}: {e}", from.display()));
}

#[test]
fn a_shell_runs_another_application_inside_itself() {
    if !tool_exists("node") {
        eprintln!("skipped: needs node to run a page");
        return;
    }
    if !wasm_target_installed() {
        eprintln!("skipped: needs the wasm32-unknown-unknown target");
        return;
    }

    let dir = temp_dir("shell");
    // Everything the shell offers, plus the one that does the offering. A
    // guest reaches only the halves its host's build carried, so this list is
    // the menu — `mail` links exactly the same five and gets them all.
    for module in [
        "guest", "dom", "storage", "router", "console", "timer", "arrays", "strings",
    ] {
        archive(&dir, module);
    }

    let shell_src = dir.join("shell.code");
    let mail_src = dir.join("mail.code");
    fs::write(&shell_src, SHELL).expect("write the shell");
    fs::write(&mail_src, MAIL).expect("write the application");

    // Each in its own directory: `host.mjs` is written beside the module it
    // belongs to, and two builds sharing a directory would leave one page's
    // half answering the other page's module.
    fs::create_dir_all(dir.join("shell")).expect("create shell/");
    fs::create_dir_all(dir.join("mail")).expect("create mail/");
    code::compile_file(
        &shell_src,
        code::BuildTarget::Wasm,
        &dir.join("shell/shell.wasm"),
        false,
    )
    .expect("build the shell for wasm");
    code::compile_file(
        &mail_src,
        code::BuildTarget::Wasm,
        &dir.join("mail/mail.wasm"),
        false,
    )
    .expect("build the application for wasm");

    let probe = dir.join("page.mjs");
    fs::write(&probe, PROBE).expect("write the page");
    let output = Command::new("node")
        .arg("page.mjs")
        .current_dir(&dir)
        .output()
        .expect("run the page under node");
    assert!(
        output.status.success(),
        "the page did not hold: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `Where` — what `router` answers about the *page*, not the route.
///
/// Not a hosting test: this is `router`'s own new handler, tested here
/// because this file already has what's needed to build and run a browser
/// module under Node. `Route`/`Navigate`/`Watch` are the part of the address
/// an application controls; `Where` is everything before it — the scheme,
/// the host, the port an application needs to reach a service of its own,
/// which no module otherwise knows how to name for it.
#[test]
fn where_answers_the_pages_own_address() {
    if !tool_exists("node") {
        eprintln!("skipped: needs node to run a page");
        return;
    }
    if !wasm_target_installed() {
        eprintln!("skipped: needs the wasm32-unknown-unknown target");
        return;
    }

    let dir = temp_dir("where");
    archive(&dir, "router");

    let src = dir.join("where.code");
    fs::write(
        &src,
        r#"link "router.a" as router

Whereabouts { } =>
    send Where { } to router get w
    return w
"#,
    )
    .expect("write the fixture");
    code::compile_file(
        &src,
        code::BuildTarget::Wasm,
        &dir.join("where.wasm"),
        false,
    )
    .expect("build where.code for wasm");

    let probe = dir.join("probe.mjs");
    fs::write(
        &probe,
        r#"import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";

const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    throw new Error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`);
  }
};

const host = createHost({ log: () => {} });
const { instance } = await WebAssembly.instantiate(readFileSync("./where.wasm"), { env: host.env });
if (host.start(instance) !== 0) throw new Error("did not start");

// No page at all — the same fact a program opened straight off disk faces.
check("a page with no address answered something other than the honest gap",
  host.ask({ _class: "Whereabouts" }),
  { _class: "WhereResult", origin: null, protocol: null, hostname: null, port: null, search: "" });

// The address this module reads is not held anywhere of its own; asking
// again after the page changed answers the page as it is now.
globalThis.location = {
  origin: "http://192.0.2.1:8923",
  protocol: "http:",
  hostname: "192.0.2.1",
  port: "8923",
};
check("the page's own address did not come back whole",
  host.ask({ _class: "Whereabouts" }),
  { _class: "WhereResult", origin: "http://192.0.2.1:8923", protocol: "http", hostname: "192.0.2.1", port: "8923", search: "" });
"#,
    )
    .expect("write the probe");

    let output = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run the probe under node");
    assert!(
        output.status.success(),
        "Where did not answer the page's own address: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `json` in a browser: text that `storage` kept comes back as a value.
///
/// Since 2.38 the module answers inside the page's wasm with the runtime's
/// own reader and writer; the page has no `json` half to ask. What is
/// asserted here is the contract — `_class` dropped on the way out and
/// nothing else, a whole number written whole, text that is not JSON (by
/// JSON's own grammar) answered as an `Exception` — and the round trip
/// through `storage` that a page needs: keep a value as text, read it back.
#[test]
fn json_reads_back_what_storage_kept() {
    if !tool_exists("node") || !wasm_target_installed() {
        eprintln!("skipped: needs node and wasm32-unknown-unknown");
        return;
    }
    let dir = temp_dir("json-page");
    for module in ["json", "storage"] {
        archive(&dir, module);
    }
    let src = dir.join("keep.code");
    fs::write(
        &src,
        r#"link "json.a" as json
link "storage.a" as store

Keep { value ∈ Any } =>
    send Stringify { value = value } to json get text
    send Set { key = "kept", value = text.value } to store get saved
    return Kept { ok = saved.ok, text = text.value }

Recall {} =>
    send Get { key = "kept" } to store get kept
    send Parse { text = kept.value } to json get back
    return back

Pretty { value ∈ Any } =>
    send Stringify { value = value, pretty = true } to json get text
    return text

Read { text ∈ Any } =>
    send Parse { text = text } to json get back
    return back

ReadWide { text ∈ String } =>
    send Parse { text = text, wide_as_text = true } to json get back
    return back

Echo { value ∈ Any } =>
    return Echoed { value = value, text = "$value" }
"#,
    )
    .expect("write the fixture");
    code::compile_file(&src, code::BuildTarget::Wasm, &dir.join("keep.wasm"), false)
        .expect("build keep.code for wasm");

    let probe = dir.join("probe.mjs");
    fs::write(
        &probe,
        r#"import { readFileSync } from "node:fs";
import { createHost } from "./host.mjs";

const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    throw new Error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`);
  }
};

// A store of the page's own, since node has none.
const memory = new Map();
globalThis.localStorage = {
  getItem: (k) => (memory.has(k) ? memory.get(k) : null),
  setItem: (k, v) => memory.set(k, String(v)),
  removeItem: (k) => memory.delete(k),
};

const host = createHost({ log: () => {} });
const { instance } = await WebAssembly.instantiate(readFileSync("./keep.wasm"), { env: host.env });
if (host.start(instance) !== 0) throw new Error("did not start");

// Out: `_class` dropped at every depth, nothing else touched, 2.0 written as 2.
const kept = host.ask({ _class: "Keep", value: { _class: "Delta", added: [{ _class: "Task", id: "t1", _id: "row", n: 2.0 }], removed: [] } });
check("the text kept is not the machine half's", kept.text, '{"added":[{"id":"t1","_id":"row","n":2}],"removed":[]}');
check("storage refused the text", kept.ok, true);

// Back: the value the program had, less the plumbing.
check("the value did not come back whole",
  host.ask({ _class: "Recall" }),
  { _class: "ParseResult", value: { added: [{ id: "t1", _id: "row", n: 2 }], removed: [] } });

check("pretty is not two spaces",
  host.ask({ _class: "Pretty", value: { a: [1] } }).value,
  ['{', '  "a": [', '    1', '  ]', '}'].join("\n"));

// Text that is not JSON is an Exception, named, not a value or a crash.
const bad = host.ask({ _class: "Read", text: "{not json" });
check("bad text was not an Exception", [bad._class, bad.source], ["Exception", "json"]);
const missing = host.ask({ _class: "Read", text: null });
check("a missing text was not an Exception", [missing._class, missing.source], ["Exception", "json"]);

// JSON's grammar, not more: what JSON.parse refuses, this refuses too.
for (const text of ["01", "1.", ".5", "1e", "[1,]", "{\"a\":1}x", "\"a\tb\"", "[1] [2]", "", "  ", "\"\\u0000\""]) {
  check(`${JSON.stringify(text)} was read`, host.ask({ _class: "Read", text })._class, "Exception");
}
check("a deep document was not refused",
  host.ask({ _class: "Read", text: "[".repeat(100000) + "]".repeat(100000) })._class, "Exception");
check("512 levels were refused",
  host.ask({ _class: "Read", text: "[".repeat(512) + "]".repeat(512) })._class, "ParseResult");
// A whole number no Number holds is refused or a text, as on a machine; one
// that is a Number already, in an event of the page's, passes either way.
check("a wide number was not refused",
  host.ask({ _class: "Read", text: '{"id":9007199254740993}' }).message,
  "a Number cannot hold 9007199254740993 (byte 6); `wide_as_text = true` reads it as a String");
check("a wide number was not a text",
  host.ask({ _class: "ReadWide", text: '[9007199254740993,1152921504606846976,1152921504606847000,1e23,7]' }).value,
  ["9007199254740993", 2 ** 60, "1152921504606847000", 1e23, 7]);
for (const n of [2 ** 53, 2 ** 60, 2 ** 80, 1e21, 1e300, -(2 ** 70)]) {
  const back = host.ask({ _class: "Echo", value: n });
  check(`${n} did not pass`, back.value, n);
  check(`${n} was not written in full`, back.text, BigInt(n).toString());
  check(`${n} was not read back`, host.ask({ _class: "Read", text: back.text }).value, n);
}
check("half a surrogate pair did not read as U+FFFD",
  host.ask({ _class: "Read", text: '"\\ud800x"' }).value, "\ufffdx");
check("escapes did not read back",
  host.ask({ _class: "Read", text: '" \\" \\\\ \\/ \\b \\f \\n \\r \\t \\u00e9 \\ud83d\\ude00 "' }).value,
  ' " \\ / \b \f \n \r \t é 😀 ');
check("numbers did not read as JSON reads them",
  host.ask({ _class: "Read", text: "[0, -0.5, 1e3, 2E-2, 1.5e+2]" }).value, [0, -0.5, 1000, 0.02, 150]);

// Out, every control character escaped the way JSON.stringify escapes it.
const control = Array.from({ length: 32 }, (_, i) => String.fromCharCode(i)).join("").slice(1) + '"\\é😀';
check("text was not written as JSON.stringify writes it",
  host.ask({ _class: "Pretty", value: [control, { k: control }] }).value,
  JSON.stringify([control, { k: control }], null, 2));
check("empty containers were not written whole",
  host.ask({ _class: "Pretty", value: { a: [], b: {}, c: { _class: "Gone" } } }).value,
  '{\n  "a": [],\n  "b": {},\n  "c": {}\n}');
"#,
    )
    .expect("write the probe");

    let output = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run the probe under node");
    assert!(
        output.status.success(),
        "json in a page did not hold: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A network reply fires a handler which reads a timer's synchronous answer,
/// then continues doing work. It uses both real module archives and their generated JavaScript halves.
#[test]
fn a_network_callback_can_read_a_timer_answer_and_continue() {
    if !tool_exists("node") || !wasm_target_installed() {
        eprintln!("skipped: needs node and wasm32-unknown-unknown");
        return;
    }
    let dir = temp_dir("callback-answer");
    for module in ["net_client", "timer"] {
        archive(&dir, module);
    }
    let src = dir.join("callback.code");
    fs::write(
        &src,
        r#"
link "net_client.a" as net
link "timer.a" as clock
read_answer = false
continued = false
Reply { … } =>
    send Delay { ms = 1, then = Later {} } to clock get d
    read_answer = d.value > 0
    send Continue {} to this
Continue {} =>
    continued = true
Later {} =>
    continued = continued and read_answer
Status {} =>
    return StatusResult { read_answer = read_answer, continued = continued }
send Config { url = "http://example.test:80/" } to net get configured
assert configured.ok
send Send { particle = Ping {} } to net get sent
assert sent.ok
"#,
    )
    .expect("write callback fixture");
    code::compile_file(
        &src,
        code::BuildTarget::Wasm,
        &dir.join("callback.wasm"),
        false,
    )
    .expect("build callback fixture");
    fs::write(dir.join("probe.mjs"), r#"
import { readFileSync } from 'node:fs';
import { createHost } from './host.mjs';
globalThis.fetch = async () => ({ status: 200, text: async () => '{"_class":"Reply"}' });
const host = createHost();
const { instance } = await WebAssembly.instantiate(readFileSync('./callback.wasm'), { env: host.env });
host.start(instance);
await new Promise(resolve => setTimeout(resolve, 30));
const answer = host.ask({ _class: 'Status' });
if (!answer?.read_answer || !answer?.continued)
    throw new Error('callback stopped: ' + JSON.stringify(answer));
"#).expect("write callback probe");
    let output = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run node");
    assert!(
        output.status.success(),
        "callback failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Two aliases of one archive must keep their destinations independently,
/// including callbacks and reconfiguration. No duplicated archive is needed.
#[test]
fn browser_clients_keep_configuration_per_linked_alias() {
    if !tool_exists("node") || !wasm_target_installed() {
        eprintln!("skipped: needs node and wasm32-unknown-unknown");
        return;
    }
    let dir = temp_dir("client-instances");
    archive(&dir, "net_client");
    let src = dir.join("clients.code");
    fs::write(
        &src,
        r#"
link "net_client.a" as auth
link new "net_client.a" as ping
replies = 0
Reply { … } =>  replies = replies + 1
Status {} =>  return StatusResult { replies = replies }
send Send { particle = Ping {} } to auth get unconfigured
assert unconfigured ∈ Exception
send Config { url = "http://example.test:80/auth" } to auth get a
assert a.ok
send Config { url = "http://example.test:81/ping" } to ping get p
assert p.ok
send Send { particle = Ping {} } to auth get first
assert first.ok
send Send { particle = Ping {} } to ping get second
assert second.ok
send Config { url = "http://example.test:82/new" } to auth get changed
assert changed.ok
send Send { particle = Ping {} } to ping get unchanged
assert unchanged.ok
send Send { particle = Ping {} } to auth get third
assert third.ok
send Send { url = "http://example.test:83/override", particle = Ping {} } to auth get override
assert override ∈ Exception
| A page may name a path instead of a host: the browser resolves it against
| the page, which is what lets one build be published behind any domain.
send Config { url = "/api/todo" } to ping get relative
assert relative.ok
send Send { particle = Ping {} } to ping get fifth
assert fifth.ok
| Still a destination, not a request: a query string is refused.
send Config { url = "/api/todo?who=me" } to ping get query
assert query ∈ Exception
"#,
    )
    .expect("write clients");
    code::compile_file(
        &src,
        code::BuildTarget::Wasm,
        &dir.join("clients.wasm"),
        false,
    )
    .expect("build two client aliases");
    fs::write(dir.join("probe.mjs"), r#"
import { readFileSync } from 'node:fs';
import { createHost } from './host.mjs';
const urls = [];
globalThis.fetch = async url => {
    urls.push(url);
    return { status: 200, text: async () => '{"_class":"Reply"}' };
};
const host = createHost();
const { instance } = await WebAssembly.instantiate(readFileSync('./clients.wasm'), { env: host.env });
host.start(instance);
await new Promise(resolve => setTimeout(resolve, 0));
const expected = ['http://example.test:80/auth', 'http://example.test:81/ping',
    'http://example.test:81/ping', 'http://example.test:82/new', '/api/todo'];
if (JSON.stringify(urls) !== JSON.stringify(expected)) throw new Error('destinations crossed: ' + urls);
if (host.ask({ _class: 'Status' })?.replies !== 5) throw new Error('lost replies');
"#).expect("write instance probe");
    let output = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run node");
    assert!(
        output.status.success(),
        "client instances: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
