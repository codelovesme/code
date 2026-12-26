// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The page's half never reads 2 GiB through one `TextDecoder`: Safari 18
//! counts what a decoder has read over its whole life and then refuses every
//! text with "Bad value", until the page is reloaded.

use std::fs;
use std::process::Command;

#[test]
fn text_is_read_past_what_one_decoder_allows() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: needs node");
        return;
    }
    let dir = std::env::temp_dir().join(format!("code-text-reader-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test directory");
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/web/runtime.mjs"),
        dir.join("host.mjs"),
    )
    .expect("copy the page's half");
    fs::write(
        dir.join("probe.mjs"),
        r#"
// Safari 18's rule, without the reading itself.
const Real = globalThis.TextDecoder;
let made = 0;
globalThis.TextDecoder = class {
  constructor() { this.real = new Real(); this.read = 0; made++; }
  decode(bytes) {
    this.read += bytes.length;
    if (this.read > 2 ** 31 - 1) throw new RangeError("Bad value");
    return bytes.length > 1024 ? "7" : this.real.decode(bytes);
  }
};
const { createHost } = await import("./host.mjs");
const memory = new WebAssembly.Memory({ initial: 1024 });
new Uint8Array(memory.buffer).set(new TextEncoder().encode("42"));
const host = createHost({ log: () => {} });
host.start({ exports: { memory, main: () => 0 } });
const read = (len) => host.env.code_host_number_parse(0, len);
for (let i = 0; i < 100; i++) {
  if (read(memory.buffer.byteLength) !== 7) throw new Error("a wrong answer");
  if (read(2) !== 42) throw new Error("a short text read wrongly");
}
if (made > 100) throw new Error(`a decoder for nearly every text: ${made}`);
"#,
    )
    .expect("write the probe");
    let output = Command::new("node")
        .arg("probe.mjs")
        .current_dir(&dir)
        .output()
        .expect("run node");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
