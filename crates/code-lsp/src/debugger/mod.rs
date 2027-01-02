// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code-lsp --debug-adapter`: the Debug Adapter Protocol, over the
//! interpreter.
//!
//! Three threads. The first runs the program, because its values stay on the
//! thread that made them; stopped, it answers what is asked about them. The
//! second reads what the editor sends. The third hands over what the program
//! prints: the protocol has this process's standard streams, so the program is
//! given others (`streams.rs`).

mod program;
mod streams;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use serde_json::{json, Value};

/// What the thread that reads and the one that runs the program both use.
struct Shared {
    out: Mutex<std::fs::File>,
    sequence: AtomicU64,
    /// By the file's whole path.
    breakpoints: Mutex<HashMap<PathBuf, Vec<Breakpoint>>>,
    /// Moves on when `breakpoints` changes.
    revision: AtomicU64,
    stop_at_failure: AtomicBool,
    stop_at_end: AtomicBool,
    /// The editor asked for a stop wherever the program is.
    pause: AtomicBool,
    /// Whether the program is stopped, and so answers.
    stopped: AtomicBool,
}

#[derive(Clone)]
struct Breakpoint {
    line: usize,
    condition: Option<String>,
}

impl Shared {
    fn send(&self, mut message: Value) {
        // Held until the message is out, so that they leave in their order.
        let mut out = self.out.lock().unwrap();
        message["seq"] = json!(self.sequence.fetch_add(1, Ordering::Relaxed) + 1);
        let text = message.to_string();
        // An editor that has gone is noticed by the thread that reads.
        let _ = write!(out, "Content-Length: {}\r\n\r\n{text}", text.len());
        let _ = out.flush();
    }

    fn event(&self, event: &str, body: Value) {
        self.send(json!({ "type": "event", "event": event, "body": body }));
    }

    fn answer(&self, request: &Request, body: Value) {
        self.send(json!({
            "type": "response",
            "request_seq": request.sequence,
            "command": request.command,
            "success": true,
            "body": body,
        }));
    }

    fn refuse(&self, request: &Request, message: &str, shown: bool) {
        self.send(json!({
            "type": "response",
            "request_seq": request.sequence,
            "command": request.command,
            "success": false,
            "message": message,
            "body": { "error": { "id": 1, "format": "{message}", "variables": { "message": message }, "showUser": shown } },
        }));
    }

    fn output(&self, category: &str, text: &str) {
        self.event("output", json!({ "category": category, "output": text }));
    }
}

struct Request {
    sequence: u64,
    command: String,
    arguments: Value,
}

fn read(input: &mut impl BufRead) -> Option<Request> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok();
            }
        }
    }
    let mut body = vec![0; length?];
    input.read_exact(&mut body).ok()?;
    let mut message: Value = serde_json::from_slice(&body).ok()?;
    Some(Request {
        sequence: message["seq"].as_u64().unwrap_or(0),
        command: message["command"].as_str().unwrap_or("").to_string(),
        arguments: message["arguments"].take(),
    })
}

/// Until the editor is done. The program's own words are this process's, after
/// the first two.
pub fn run() -> ! {
    // `env`'s `Args` reads the process's: where the program's begin.
    std::env::set_var("CODE_ARGS_FROM", format!("{}:2", std::process::id()));
    let streams = match streams::take() {
        Ok(streams) => streams,
        Err(error) => {
            eprintln!("code-lsp: {error}");
            std::process::exit(1);
        }
    };
    let shared = Arc::new(Shared {
        out: Mutex::new(streams.output),
        sequence: AtomicU64::new(0),
        breakpoints: Mutex::default(),
        revision: AtomicU64::new(0),
        stop_at_failure: AtomicBool::new(false),
        stop_at_end: AtomicBool::new(false),
        pause: AtomicBool::new(false),
        stopped: AtomicBool::new(false),
    });
    let printed: Vec<_> = streams
        .printed
        .into_iter()
        .map(|(category, from)| {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || forward(from, category, &shared))
        })
        .collect();

    let (to_program, requests) = mpsc::channel();
    let listening = Arc::clone(&shared);
    let input = BufReader::new(streams.input);
    std::thread::spawn(move || listen(input, &listening, &to_program));

    let printed = Rc::new(RefCell::new(printed));
    let (last, words) = (Arc::clone(&shared), Rc::clone(&printed));
    let code = program::run(&shared, requests, move |code| end(code, &last, &words));
    end(code, &shared, &printed)
}

/// Tells the editor that the program has ended, once it has all the program
/// printed.
fn end(code: i32, shared: &Shared, printed: &RefCell<Vec<JoinHandle<()>>>) -> ! {
    streams::close();
    for thread in printed.take() {
        let _ = thread.join();
    }
    shared.event("exited", json!({ "exitCode": code }));
    shared.event("terminated", json!({}));
    // `listen` ends this process once the editor has let go.
    loop {
        std::thread::park();
    }
}

/// What the program prints, as it prints it. A character may arrive in two
/// parts.
fn forward(mut from: impl Read, category: &str, shared: &Shared) {
    let mut held = Vec::new();
    let mut part = [0; 8192];
    loop {
        let read = match from.read(&mut part) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        held.extend_from_slice(&part[..read]);
        let whole = match std::str::from_utf8(&held) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            _ => held.len(),
        };
        if whole > 0 {
            shared.output(category, &String::from_utf8_lossy(&held[..whole]));
            held.drain(..whole);
        }
    }
    if !held.is_empty() {
        shared.output(category, &String::from_utf8_lossy(&held));
    }
}

fn listen(mut input: impl BufRead, shared: &Shared, to_program: &mpsc::Sender<Request>) {
    while let Some(request) = read(&mut input) {
        match request.command.as_str() {
            "initialize" => {
                shared.answer(&request, abilities());
                shared.event("initialized", json!({}));
            }
            "setBreakpoints" => {
                let body = set_breakpoints(shared, &request.arguments);
                shared.answer(&request, body);
            }
            "setExceptionBreakpoints" => {
                let filters = &request.arguments["filters"];
                let wanted = |name| {
                    filters
                        .as_array()
                        .is_some_and(|all| all.contains(&json!(name)))
                };
                shared
                    .stop_at_failure
                    .store(wanted("handler"), Ordering::Relaxed);
                shared
                    .stop_at_end
                    .store(wanted("program"), Ordering::Relaxed);
                shared.answer(&request, json!({}));
            }
            "threads" => {
                shared.answer(
                    &request,
                    json!({ "threads": [{ "id": 1, "name": "program" }] }),
                );
            }
            "pause" => {
                shared.pause.store(true, Ordering::Relaxed);
                shared.answer(&request, json!({}));
            }
            "disconnect" | "terminate" => {
                shared.answer(&request, json!({}));
                if request.command == "terminate" {
                    shared.event("terminated", json!({}));
                }
                break;
            }
            "launch" | "configurationDone" => pass(request, shared, to_program),
            "continue" | "next" | "stepIn" | "stepOut" | "stackTrace" | "scopes" | "variables"
            | "evaluate" => {
                let goes_on = matches!(
                    request.command.as_str(),
                    "continue" | "next" | "stepIn" | "stepOut"
                );
                let stopped = match goes_on {
                    // What comes after it is not for the program: it runs.
                    true => shared.stopped.swap(false, Ordering::AcqRel),
                    false => shared.stopped.load(Ordering::Acquire),
                };
                if !stopped {
                    shared.refuse(&request, "the program is running", false);
                } else {
                    pass(request, shared, to_program);
                }
            }
            other => {
                let message = format!("'{other}' is not something this debugger does");
                shared.refuse(&request, &message, false);
            }
        }
    }
    std::process::exit(0);
}

fn pass(request: Request, shared: &Shared, to_program: &mpsc::Sender<Request>) {
    if let Err(mpsc::SendError(request)) = to_program.send(request) {
        shared.refuse(&request, "the program has ended", false);
    }
}

fn abilities() -> Value {
    json!({
        "supportsConfigurationDoneRequest": true,
        "supportsConditionalBreakpoints": true,
        "supportsEvaluateForHovers": true,
        "supportsTerminateRequest": true,
        "exceptionBreakpointFilters": [
            {
                "filter": "program",
                "label": "The error that ends the program",
                "default": true,
            },
            {
                "filter": "handler",
                "label": "Every handler that fails",
                "description": "Where a statement could not finish, before its handler answers an Exception",
                "default": false,
            },
        ],
    })
}

/// A breakpoint stands where a statement starts: on its own line, or on the
/// next one that has any.
fn set_breakpoints(shared: &Shared, arguments: &Value) -> Value {
    let path = arguments["source"]["path"].as_str().unwrap_or("");
    let path = whole(Path::new(path));
    let lines = std::fs::read_to_string(&path)
        .map_err(|error| error.to_string())
        .and_then(|text| code::debug::lines(&text));
    let mut set = Vec::new();
    let mut said = Vec::new();
    for asked in arguments["breakpoints"].as_array().into_iter().flatten() {
        let line = asked["line"].as_u64().unwrap_or(0) as usize;
        let found = match &lines {
            Ok(lines) => lines
                .iter()
                .find(|at| **at >= line)
                .ok_or("no statement starts here or below"),
            Err(message) => Err(message.as_str()),
        };
        said.push(match found {
            Ok(at) => {
                let condition = asked["condition"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty());
                set.push(Breakpoint {
                    line: *at,
                    condition: condition.map(str::to_string),
                });
                json!({ "verified": true, "line": at })
            }
            Err(message) => json!({ "verified": false, "line": line, "message": message }),
        });
    }
    shared.breakpoints.lock().unwrap().insert(path, set);
    shared.revision.fetch_add(1, Ordering::Release);
    json!({ "breakpoints": said })
}

/// One spelling for one file.
fn whole(path: &Path) -> PathBuf {
    code::paths::canonical(path).unwrap_or_else(|_| path.to_path_buf())
}
