// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code repl`, with its lines from a pipe.

#[path = "support/modules.rs"]
mod modules;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn repl(dir: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("repl")
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run code repl")
}

/// What a session prints for `lines`, and what it says is wrong.
fn session(dir: &Path, lines: &str) -> (String, String) {
    let mut child = repl(dir);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(lines.as_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out.stdout), text(out.stderr))
}

#[test]
fn a_session_goes_on_after_an_error() {
    let (shown, wrong) = session(
        &std::env::temp_dir(),
        "x = 20\n\
         x + 1\n\
         Double { n ∈ Number } =>\n    twice = n * 2\n\n    return Doubled { n = twice }\n\
         send Double { n = x } to this\n\
         x = nope\n\
         [1,\n 2]\n\
         [\n    1\n    x\n]\n\
         exit\n\
         x\n",
    );
    assert_eq!(shown, "21\nDoubled { n = 40 }\n[1, 20]\n");
    assert_eq!(wrong.matches("error: ").count(), 2, "{wrong}");
    assert!(
        wrong.contains("undefined variable 'nope' [undefined-variable]\n --> session:1:5"),
        "{wrong}"
    );
}

/// A module's handlers answer at the prompt, and what one sends by itself is
/// handled while nothing is typed.
#[test]
fn a_linked_module_answers_and_is_heard() {
    let dir = std::env::temp_dir().join(format!("code-repl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["console", "strings", "timer"] {
        modules::place(modules::build_so(name), dir.join(format!("{name}.so"))).unwrap();
    }
    let mut child = repl(&dir);
    let mut stdin = child.stdin.take().unwrap();
    // An entry that is refused shows nothing, and the prompt waits for more:
    // a line that does not come is a failure, not something to wait for.
    let out = BufReader::new(child.stdout.take().unwrap());
    let (said, shown) = std::sync::mpsc::channel();
    std::thread::spawn(move || out.lines().try_for_each(|line| said.send(line.unwrap())));
    let next = || shown.recv_timeout(Duration::from_secs(60)).unwrap();
    stdin
        .write_all(
            "link \"strings.so\" as s\n\
              send Upper { value = \"abc\" } to s get { value }\n\
              value\n\
              link \"console.so\" as console\n\
              link \"timer.so\" as timer\n\
              Fired =>\n    send Print { value = \"fired\" } to console\n    return Done\n\
              send Delay { ms = 20, then = { _class = \"Fired\" } } to timer get started\n\
              send Delay { ms = 60000, then = { _class = \"Fired\" } } to timer get later\n"
                .as_bytes(),
        )
        .unwrap();
    assert_eq!(next(), "\"ABC\"");
    assert_eq!(next(), "fired");
    // Leaving does not wait for the other one.
    drop(stdin);
    assert!(child.wait().unwrap().success());
    std::fs::remove_dir_all(&dir).unwrap();
}
