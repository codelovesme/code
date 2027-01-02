// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `media`'s page half says how loud a recording is when asked: with
//! `level_every_ms` it fires `Level { value }` that often, 0 for a quiet
//! room and higher for a voice; unasked it fires none; and a level-only
//! recording does not end itself on the voice going quiet. Run under node
//! against a stand-in microphone whose level the probe sets.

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
fn a_recording_says_how_loud_it_is_when_asked() {
    if !tool_exists("node") {
        eprintln!("skipped: needs node");
        return;
    }
    let half = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/modules/media/page.mjs");
    let dir = std::env::temp_dir().join(format!("code-media-level-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the probe dir");
    let probe = dir.join("probe.mjs");
    fs::write(
        &probe,
        format!(
            r#"import {{ readFileSync }} from "node:fs";
const half = new Function("return (" + readFileSync({half:?}, "utf8") + ")")();

// The microphone's level, set by the test: 0 is a quiet room, 0.3 a voice.
let level = 0;
class AudioContext {{
  createAnalyser() {{
    return {{ fftSize: 0, getFloatTimeDomainData(buf) {{ buf.fill(level); }} }};
  }}
  createMediaStreamSource() {{ return {{ connect() {{}} }}; }}
  close() {{ return Promise.resolve(); }}
}}
globalThis.AudioContext = AudioContext;

const recorders = [];
class MediaRecorder {{
  constructor(stream) {{ this.stream = stream; this.mimeType = "audio/webm"; this.state = "inactive"; recorders.push(this); }}
  start() {{ this.state = "recording"; }}
  stop() {{
    if (this.state !== "recording") throw new Error("inactive");
    this.state = "inactive";
    this.ondataavailable({{ data: {{ size: 3 }} }});
    this.onstop();
  }}
}}
globalThis.MediaRecorder = MediaRecorder;
globalThis.Blob = class {{ constructor(parts, opts) {{ this.parts = parts; this.type = opts.type; }} }};
globalThis.FileReader = class {{
  readAsDataURL(blob) {{ this.result = "data:" + blob.type + ";base64,QUJD"; this.onload(); }}
}};
const stream = {{ getTracks: () => [{{ stop() {{}} }}] }};
Object.defineProperty(globalThis, "navigator", {{ get: () => ({{ mediaDevices: {{ getUserMedia: () => Promise.resolve(stream) }} }}), configurable: true }});

const fired = [];
const doc = {{ body: null, querySelector: () => null, createElement: () => ({{}}) }};
const [, media] = half({{ doc, fire: (p) => fired.push(p), asking() {{ return this.fire; }} }});
const check = (what, got, want) => {{
  if (JSON.stringify(got) !== JSON.stringify(want)) {{
    console.error(`${{what}}: got ${{JSON.stringify(got)}}, wanted ${{JSON.stringify(want)}}`);
    process.exit(1);
  }}
}};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const recorded = () => fired.filter((p) => p._class === "Recorded");

const levels = () => fired.filter((p) => p._class === "Level").map((p) => p.value);

// Asked for every 100 ms: quiet reads 0, a voice reads high.
media({{ _class: "Record", level_every_ms: 100 }});
await wait(50);
level = 0;
await wait(320);
const quiet = levels();
if (quiet.length < 2 || quiet.some((v) => v !== 0)) {{ console.error("quiet levels " + JSON.stringify(quiet)); process.exit(1); }}
fired.length = 0;
level = 0.3;
await wait(320);
const loud = levels();
if (loud.length < 2 || loud.some((v) => v !== 1)) {{ console.error("loud levels " + JSON.stringify(loud)); process.exit(1); }}
// A voice then quiet does not end a recording that only asked for its level.
level = 0;
await wait(500);
check("a level-only recording ended itself", recorded(), []);
media({{ _class: "StopRecording" }});
await wait(20);
check("the level-only recording did not stop on request", recorded().length, 1);
// Stopped, it says nothing more.
fired.length = 0;
await wait(250);
check("levels after the stop", levels(), []);

// Unasked, no level at all — with or without silence.
media({{ _class: "Record", until_silence_ms: 200 }});
await wait(50);
level = 0.3;
await wait(300);
check("an unasked recording fired levels", levels(), []);
media({{ _class: "StopRecording" }});
await wait(20);

// Asked faster than it is read: no more often than every 50 ms.
fired.length = 0;
media({{ _class: "Record", level_every_ms: 1 }});
await wait(30);
await wait(500);
const fast = levels().length;
if (fast > 12) {{ console.error("too many levels: " + fast); process.exit(1); }}
media({{ _class: "StopRecording" }});
await wait(20);
process.exit(0);
"#
        ),
    )
    .expect("write the probe");

    let output = Command::new("node")
        .arg(&probe)
        .output()
        .expect("run the probe under node");
    assert!(
        output.status.success(),
        "media's level did not hold: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
