// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! `canvas`'s board: a picture held, a line painted under the finger and heard
//! of once it is finished, two fingers looking closer, what is rubbed out, and
//! a file of the drawing — whole, or in strips when one canvas cannot hold it.
//! Run under node with a canvas that records; the probe is
//! `canvas_board_probe.mjs`.

use std::path::Path;
use std::process::Command;

#[test]
fn a_board_is_drawn_on_looked_at_closer_and_made_a_file() {
    if Command::new("node")
        .arg("--version")
        .output()
        .map(|o| !o.status.success())
        .unwrap_or(true)
    {
        eprintln!("skipped: needs node");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("node")
        .arg(root.join("tests/canvas_board_probe.mjs"))
        .arg(root.join("crates/modules/canvas/page.mjs"))
        .output()
        .expect("run the probe under node");
    assert!(
        output.status.success(),
        "canvas's board did not hold: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
