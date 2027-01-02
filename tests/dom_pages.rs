// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `Render { page }`: a page just opened starts at its top, one returned to is
//! where the reader left it, and a redraw of the same page moves nothing.

use std::fs;
use std::path::Path;
use std::process::Command;

fn tool_exists(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn a_named_page_opens_at_its_top_and_is_returned_to_where_it_was_left() {
    if !tool_exists("node") {
        eprintln!("skipped: needs node");
        return;
    }
    let half = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/modules/dom/page.mjs");
    let dir = std::env::temp_dir().join(format!("code-dom-pages-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the probe dir");
    let probe = dir.join("probe.mjs");
    let source = fs::read_to_string(&half).expect("read the page half");
    let mut script = format!("const half = new Function(\"return (\" + {source:?} + \")\")();\n");
    script.push_str(
        r##"
let doc;

class El {
  constructor(tag) {
    this.tagName = tag.toUpperCase(); this.nodeType = 1; this.children = [];
    this.parentNode = null; this.attrs = {}; this.isConnected = true;
    this.scrollTop = 0; this.scrollLeft = 0;
  }
  addEventListener() {}
  setAttribute(k, v) { this.attrs[k] = String(v); }
  removeAttribute(k) { delete this.attrs[k]; }
  hasAttribute(k) { return k in this.attrs; }
  getAttribute(k) { return this.attrs[k] ?? null; }
  appendChild(child) { child.parentNode = this; this.children.push(child); return child; }
  replaceChildren(...children) { this.children = []; for (const c of children) this.appendChild(c); }
  contains(other) { for (let n = other; n; n = n.parentNode) if (n === this) return true; return false; }
  focus() { doc.activeElement = this; }
  walk() { return this.children.flatMap(c => [c, ...(c.walk ? c.walk() : [])]); }
  querySelector() { return null; }
  querySelectorAll() { return []; }
}

const body = new El("body");
const app = new El("div");
const side = new El("div");
body.appendChild(app); body.appendChild(side);
doc = {
  body, head: new El("head"), activeElement: body, scrollingElement: body,
  createElement: (tag) => new El(tag),
  createElementNS: (ns, tag) => new El(tag),
  createTextNode: (text) => ({ nodeType: 3, textContent: text, children: [] }),
  querySelector: (sel) => (sel === "#side" ? side : app),
  querySelectorAll: () => [],
  getElementById: () => null,
  addEventListener() {},
};
globalThis.scrollX = 0; globalThis.scrollY = 0;
globalThis.scrollTo = (x, y) => { globalThis.scrollX = x; globalThis.scrollY = y; };

const [, dom] = half({ doc, fire: () => {}, asking() { return this.fire; } });
const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) { console.error(`${what}: ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`); process.exit(1); }
};
const at = (y) => { globalThis.scrollY = y; body.scrollTop = y; app.scrollTop = y / 2; };
const now = () => [globalThis.scrollY, body.scrollTop, app.scrollTop];
let nth = 0;
const draw = (page, into, root = "div") => dom({ _class: "Render", ...(into ? { into } : {}), ...(page === undefined ? {} : { page }), tree: { tag: root, children: [{ tag: "input" }, `${nth++}`] } });

// Unnamed, a render keeps the scroll, as it always did.
at(300); draw();
check("an unnamed render moved the reader", now(), [300, 300, 150]);

// The first name says where the reader already is.
draw("list");
check("naming the page on screen moved the reader", now(), [300, 300, 150]);
at(640); draw("list");
check("a redraw of the same page moved the reader", now(), [640, 640, 320]);

draw("item:1");
check("a new page did not open at its top", now(), [0, 0, 0]);
at(90); draw("item:1");
check("a redraw of the new page moved the reader", now(), [90, 90, 45]);
draw();
check("an unnamed render between pages moved the reader", now(), [90, 90, 45]);

// Back is where the list was left; the item is new again after that.
draw("list");
check("going back lost the reader's place", now(), [640, 640, 320]);
draw("item:1");
check("a page opened again kept its old place", now(), [0, 0, 0]);

// Two levels down, and back over both at once.
at(50); draw("part");
check("the deeper page did not open at its top", now(), [0, 0, 0]);
draw("list");
check("going back two levels lost the reader's place", now(), [640, 640, 320]);

// Another target's pages are its own.
draw("item:1", "#side");
check("naming another target's page moved the reader", now(), [640, 640, 320]);

// The caret comes back to a page redrawn from scratch, and is not handed to
// the control at the same place on another page.
const input = () => app.children[0].children[0];
input().focus();
draw("list", undefined, "section");
check("the caret left a page that stayed", doc.activeElement === input(), true);
draw("item:2", undefined, "div");
check("the caret went to another page's control", doc.activeElement === input(), false);
"##,
    );
    fs::write(&probe, script).expect("write the probe");
    let out = Command::new("node").arg(&probe).output().expect("run node");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
