// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code-lsp --debug-adapter`, asked as an editor asks it.

#[path = "../../../tests/support/modules.rs"]
mod modules;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

struct Editor {
    child: Child,
    input: ChildStdin,
    messages: Receiver<Value>,
    asked: u64,
    /// Events that came while an answer was waited for.
    early: Vec<Value>,
    printed: String,
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Editor {
    /// With `file` launched and `breakpoints` in it.
    fn debugging(file: &Path, launch: Value, breakpoints: Value) -> Editor {
        let mut child = Command::new(env!("CARGO_BIN_EXE_code-lsp"))
            .args(["--debug-adapter", "one", "two words"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            while let Some(message) = read(&mut output) {
                if sender.send(message).is_err() {
                    return;
                }
            }
        });
        let mut editor = Editor {
            child,
            input,
            messages,
            asked: 0,
            early: Vec::new(),
            printed: String::new(),
        };
        editor
            .ask("initialize", json!({ "adapterID": "code" }))
            .unwrap();
        editor.event("initialized");
        let mut arguments = launch;
        arguments["program"] = json!(file);
        // Editors differ in whether they wait for the answer to this one.
        let launched = editor.send("launch", arguments);
        let set = json!({ "source": { "path": file }, "breakpoints": breakpoints });
        editor.ask("setBreakpoints", set).unwrap();
        editor
            .ask("setExceptionBreakpoints", json!({ "filters": ["program"] }))
            .unwrap();
        editor.ask("configurationDone", json!({})).unwrap();
        // Its answer may have come already.
        editor
            .early
            .retain(|message| message["request_seq"] != launched);
        editor
    }

    fn send(&mut self, command: &str, arguments: Value) -> u64 {
        self.asked += 1;
        let message = json!({
            "seq": self.asked,
            "type": "request",
            "command": command,
            "arguments": arguments,
        });
        let body = message.to_string();
        write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.input.flush().unwrap();
        self.asked
    }

    fn next(&mut self) -> Value {
        let wait = Duration::from_secs(20);
        self.messages
            .recv_timeout(wait)
            .expect("the adapter says nothing")
    }

    fn ask(&mut self, command: &str, arguments: Value) -> Result<Value, String> {
        let asked = self.send(command, arguments);
        loop {
            let message = self.next();
            if message["type"] == "response" && message["request_seq"] == asked {
                return match message["success"].as_bool() {
                    Some(true) => Ok(message["body"].clone()),
                    _ => Err(message["message"].as_str().unwrap().to_string()),
                };
            }
            self.early.push(message);
        }
    }

    /// The next event but for what is printed, which has to be this one.
    fn event(&mut self, wanted: &str) -> Value {
        loop {
            let message = match self.early.is_empty() {
                true => self.next(),
                false => self.early.remove(0),
            };
            if message["event"] == "output" {
                self.printed += message["body"]["output"].as_str().unwrap();
            } else if message["type"] == "event" {
                assert_eq!(message["event"], wanted, "{message}");
                return message["body"].clone();
            }
        }
    }

    fn go(&mut self, command: &str) {
        self.ask(command, json!({ "threadId": 1 })).unwrap();
    }

    /// Where it stops next, and why: `breakpoint Greet:5 main.code:24`.
    fn stop(&mut self) -> String {
        let why = self.event("stopped")["reason"]
            .as_str()
            .unwrap()
            .to_string();
        let frames = self.ask("stackTrace", json!({ "threadId": 1 })).unwrap();
        frames["stackFrames"]
            .as_array()
            .unwrap()
            .iter()
            .fold(why, |said, frame| {
                format!(
                    "{said} {}:{}",
                    frame["name"].as_str().unwrap(),
                    frame["line"]
                )
            })
    }

    /// Goes on by `command`, to where it stops.
    fn after(&mut self, command: &str) -> String {
        self.go(command);
        self.stop()
    }

    /// What a frame shows, `Names.who` and so on; the top one is 0.
    fn shown(&mut self, frame: usize) -> HashMap<String, String> {
        let frames = self.ask("stackTrace", json!({ "threadId": 1 })).unwrap();
        let id = &frames["stackFrames"][frame]["id"];
        let scopes = self.ask("scopes", json!({ "frameId": id })).unwrap();
        let mut shown = HashMap::new();
        for scope in scopes["scopes"].as_array().unwrap() {
            for value in self.parts(scope) {
                let text = |key: &str| value[key].as_str().unwrap().to_string();
                let scope = scope["name"].as_str().unwrap();
                shown.insert(format!("{scope}.{}", text("name")), text("value"));
            }
        }
        shown
    }

    fn parts(&mut self, of: &Value) -> Vec<Value> {
        let reference = json!({ "variablesReference": of["variablesReference"] });
        let parts = self.ask("variables", reference).unwrap();
        parts["variables"].as_array().unwrap().clone()
    }

    fn worth(&mut self, expression: &str) -> Result<String, String> {
        let asked = json!({ "expression": expression, "context": "watch" });
        self.ask("evaluate", asked)
            .map(|value| value["result"].as_str().unwrap().to_string())
    }

    /// Runs on to the end, and gives the exit code.
    fn end(&mut self) -> i64 {
        let code = self.event("exited")["exitCode"].as_i64().unwrap();
        self.event("terminated");
        self.ask("disconnect", json!({})).unwrap();
        assert!(self.child.wait().unwrap().success());
        code
    }
}

fn read(output: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if output.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.strip_prefix("Content-Length: ") {
            Some(value) => length = value.trim().parse().ok()?,
            None if line == "\r\n" => break,
            None => panic!("the protocol's stream has something else in it: {line}"),
        }
    }
    let mut body = vec![0; length];
    output.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// A project of `files`, with the modules it links.
fn project(name: &str, linked: &[&str], files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-debug-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for module in linked {
        modules::place(modules::build_so(module), dir.join(format!("{module}.so"))).unwrap();
    }
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

const GREETING: &str = r#"link "console.so" as console
type Person = { name ∈ String }
n = 0
Greet { who ∈ Person, loud ∈ Boolean } =>
    text = "hi $who.name"
    if loud
        send Sum { of = [1, 2, { b = n }] } to this get { sum }
        text = "$text $sum"
    send Print { value = text } to console
    return Greeted { text = text }

| Adds up.
Sum { of ∈ Array } =>
    s = 0
    loop x over of
        if x ∈ Number
            s += x
    return Summed { sum = s }

send Greet { who = { name = "Ada" }, loud = true } to this get { text }
assert text = "hi Ada 3"
"#;

#[test]
fn it_stops_steps_and_shows() {
    let dir = project("steps", &["console"], &[("main.code", GREETING)]);
    let breakpoints = json!([{ "line": 4 }, { "line": 17, "condition": "x > 1" }]);
    let mut editor = Editor::debugging(&dir.join("main.code"), json!({}), breakpoints);

    // Line 4 only starts the handler: its first statement is on the next.
    assert_eq!(editor.stop(), "breakpoint Greet:5 main.code:20");
    let shown = editor.shown(0);
    assert_eq!(shown["Names.who"], r#"{ name = "Ada" }"#);
    assert_eq!(shown["Names.loud"], "true");
    assert_eq!(
        shown["Given.particle"],
        r#"Greet { who = { name = "Ada" }, loud = true }"#
    );
    assert_eq!(shown["File.n"], "0");
    assert!(!shown.contains_key("Names.text"), "{shown:?}");

    // Over a statement, and into an `emit to this`.
    assert_eq!(editor.after("next"), "step Greet:6 main.code:20");
    assert_eq!(editor.after("next"), "step Greet:7 main.code:20");
    assert_eq!(editor.after("stepIn"), "step Sum:14 Greet:7 main.code:20");
    assert_eq!(editor.shown(1)["Names.text"], r#""hi Ada""#);

    // The condition holds at the second of the three.
    assert_eq!(
        editor.after("continue"),
        "breakpoint Sum:17 Greet:7 main.code:20"
    );
    let shown = editor.shown(0);
    assert_eq!((&*shown["Names.x"], &*shown["Names.s"]), ("2", "1"));
    assert_eq!(shown["Names.of"], "[1, 2, { b = 0 }]");

    // Back out, to the statement after the `send`.
    assert_eq!(editor.after("stepOut"), "step Greet:8 main.code:20");
    assert_eq!(editor.shown(0)["Names.sum"], "3");

    // A `send` to a module is one step: what was sent, and the answer.
    assert_eq!(editor.after("next"), "step Greet:9 main.code:20");
    assert_eq!(editor.after("stepIn"), "step Greet:10 main.code:20");
    let shown = editor.shown(0);
    assert_eq!(shown["Last emit.to"], r#""module:console""#);
    assert_eq!(
        shown["Last emit.particle"],
        r#"Print { value = "hi Ada 3" }"#
    );
    assert!(
        shown["Last emit.answer"].starts_with("PrintResult"),
        "{shown:?}"
    );

    // What stands above it in the file is the file's own.
    assert_eq!(editor.after("next"), "step main.code:21");
    assert_eq!(editor.shown(0)["File.text"], r#""hi Ada 3""#);
    editor.go("continue");
    assert_eq!(editor.end(), 0);
    assert_eq!(editor.printed, "hi Ada 3\n");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn any_value_can_be_asked_for() {
    let dir = project("values", &["console"], &[("main.code", GREETING)]);
    let breakpoints = json!([{ "line": 14 }]);
    let mut editor = Editor::debugging(&dir.join("main.code"), json!({}), breakpoints);
    editor.stop();
    for (asked, worth) in [
        ("of", Ok("[1, 2, { b = 0 }]")),
        ("of[1] * 2 + n", Ok("4")),
        ("of[2].b", Ok("0")),
        ("\"$n and more\"", Ok("\"0 and more\"")),
        ("{ name = \"x\" } ∈ Person", Ok("true")),
        ("n != 1", Ok("true")),
        ("who", Err("undefined variable 'who' [undefined-variable]")),
        ("n = 4", Err("only a value can be asked for here")),
    ] {
        assert_eq!(
            editor.worth(asked),
            worth.map(String::from).map_err(String::from),
            "{asked}"
        );
    }
    // The parts of a value, by its number.
    let list = editor
        .ask("evaluate", json!({ "expression": "of" }))
        .unwrap();
    assert_eq!(
        (&list["type"], &list["indexedVariables"]),
        (&json!("Array"), &json!(3))
    );
    let parts = editor.parts(&list);
    assert_eq!(parts[2]["name"], "2");
    assert_eq!(editor.parts(&parts[2])[0]["value"], "0");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn it_stops_where_a_program_fails() {
    let text = "Go { x ∈ Any } =>\n    y = (x as { a ∈ Any }).a\n    return Went\nsend Go { x = 1 } to this get r\n\
                assert r ∈ Exception\nz = 1 / 0\n";
    let dir = project("fails", &[], &[("main.code", text)]);
    let file = dir.join("main.code");
    // The handler's failure is an answer, and stops nothing unless asked to.
    let mut editor = Editor::debugging(&file, json!({}), json!([]));
    assert_eq!(editor.stop(), "exception main.code:6");
    editor.go("continue");
    assert_eq!(editor.end(), 1);
    assert!(
        editor.printed.contains("division by zero"),
        "{}",
        editor.printed
    );

    let mut editor = Editor::debugging(&file, json!({ "stopOnEntry": true }), json!([]));
    assert_eq!(editor.stop(), "entry main.code:4");
    editor
        .ask("setExceptionBreakpoints", json!({ "filters": ["handler"] }))
        .unwrap();
    editor.go("continue");
    let why = editor.event("stopped");
    assert_eq!(
        why["text"],
        "'x' is taken as { a ∈ Any }, and the number it is given is not one"
    );
    editor.go("continue");
    assert_eq!(editor.end(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// The status is the one the program gives, and what it printed comes first.
#[test]
fn it_ends_when_the_program_ends_itself() {
    let text = "link \"console.so\" as console\nsend Print { value = \"bye\" } to console\n\
                send Exit { code = 4 } to core\nsend Print { value = \"late\" } to console\n";
    let dir = project("exits", &["console"], &[("main.code", text)]);
    let mut editor = Editor::debugging(&dir.join("main.code"), json!({}), json!([]));
    assert_eq!(editor.end(), 4);
    assert_eq!(editor.printed, "bye\n");
    let _ = std::fs::remove_dir_all(dir);
}

/// A program that waits runs on, and stops when a timer reaches a handler;
/// one in a loop is stopped from outside.
#[test]
fn it_stops_a_program_that_waits() {
    let text = "link \"timer.so\" as timer\nlink \"env.so\" as env\nlink \"part.code\"\n\
                Rang =>\n    return Heard\nsend Args to env get { value as words }\n\
                send Delay { ms = 300, then = Rang } to timer get d\nloop\n    n = 1\n";
    let part = "k = 5\nHelp =>\n    return Helped { k = k }\n";
    let files = [("main.code", text), ("part.code", part)];
    let dir = project("waits", &["timer", "env"], &files);
    let mut editor = Editor::debugging(&dir.join("main.code"), json!({}), json!([{ "line": 5 }]));
    assert_eq!(editor.worth("n"), Err("the program is running".to_string()));
    assert_eq!(editor.stop(), "breakpoint Rang:5 main.code:9");
    assert_eq!(editor.shown(0)["File.words"], r#"["one", "two words"]"#);
    editor.go("continue");
    editor.go("pause");
    assert_eq!(editor.stop(), "pause main.code:9");
    editor.ask("terminate", json!({})).unwrap();
    editor.event("terminated");
    assert!(editor.child.wait().unwrap().success());

    // A linked file's own statements.
    let mut editor = Editor::debugging(
        &dir.join("main.code"),
        json!({ "stopOnEntry": true }),
        json!([]),
    );
    assert_eq!(editor.stop(), "entry main.code:1");
    assert_eq!(editor.after("next"), "step main.code:2");
    assert_eq!(editor.after("next"), "step main.code:3");
    assert_eq!(editor.after("stepIn"), "step part.code:1 main.code:3");
    assert_eq!(editor.after("stepIn"), "step main.code:6");
    drop(editor);
    let _ = std::fs::remove_dir_all(dir);
}
