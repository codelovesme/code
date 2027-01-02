// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The program: starting it, deciding where it stops, and answering for it
//! while it is.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};

use code::debug::{Frames, Place, Watcher};
use code::interpreter::Environment;
use code::lexer::Token;
use code::loader::FilesystemResolver;
use code::session::{spelled, Session};
use code::value::Value as Held;
use serde_json::{json, Value};

use super::{whole, Breakpoint, Request, Shared};

/// Runs what the editor launches, to its end. Answers what it exits with; one
/// that ends itself does not come back, and `ended` is told.
pub fn run(
    shared: &Arc<Shared>,
    requests: mpsc::Receiver<Request>,
    ended: impl Fn(i32) + 'static,
) -> i32 {
    let mut configured = false;
    let (launch, program) = loop {
        // The sender goes only with the whole process.
        let Ok(request) = requests.recv() else {
            return 1;
        };
        if request.command == "configurationDone" {
            shared.answer(&request, json!({}));
            configured = true;
            continue;
        }
        match prepare(&request.arguments) {
            Ok(program) => {
                shared.answer(&request, json!({}));
                break (request.arguments, program);
            }
            Err(message) => {
                shared.refuse(&request, &message, true);
                return 1;
            }
        }
    };
    while !configured {
        let Ok(request) = requests.recv() else {
            return 1;
        };
        configured = request.command == "configurationDone";
        shared.answer(&request, json!({}));
    }

    let env = Environment::default();
    env.ends_with(move |code| ended(code.into()));
    if !launch["noDebug"].as_bool().unwrap_or(false) {
        let entry = launch["stopOnEntry"].as_bool().unwrap_or(false);
        env.debug(Box::new(Stepper {
            shared: Arc::clone(shared),
            requests,
            going: Cell::new(if entry { Going::Entry } else { Going::On }),
            files: RefCell::default(),
        }));
    }
    match code::interpreter::run_with(&program, env) {
        Ok(_) => 0,
        Err(message) => {
            shared.output("stderr", &format!("error: {message}\n"));
            1
        }
    }
}

/// The program at `program`, a file or a project's directory, read and checked
/// as `code run` does it, from the directory it is to run in.
fn prepare(launch: &Value) -> Result<code::ast::Program, String> {
    let asked = launch["program"].as_str().unwrap_or("");
    if asked.is_empty() {
        return Err("'program' is missing: the .code file to run, or a project's directory".into());
    }
    let mut path = whole(Path::new(asked));
    if path.is_dir() {
        path.push("main.code");
    }
    if let Some(dir) = launch["cwd"].as_str().map(Path::new).or(path.parent()) {
        std::env::set_current_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    let program = code::loader::load(&path.display().to_string(), &FilesystemResolver)?;
    code::diagnostics::refuse_errors(&program)?;
    Ok(program)
}

/// How the program goes on, and so where it stops next.
#[derive(Clone, Copy, PartialEq)]
enum Going {
    /// It has not started: at its first statement.
    Entry,
    /// Only at a breakpoint.
    On,
    /// At the next statement, wherever it is.
    In,
    /// At the next one that has no more frames than this.
    Over(usize),
}

struct Stepper {
    shared: Arc<Shared>,
    requests: mpsc::Receiver<Request>,
    going: Cell<Going>,
    files: RefCell<HashMap<PathBuf, File>>,
}

/// The breakpoints of one file, by where the statement of each starts.
struct File {
    revision: u64,
    path: PathBuf,
    /// The first statement of every line that has one.
    starts: HashMap<usize, u32>,
    stops: HashMap<u32, Breakpoint>,
}

impl Watcher for Stepper {
    fn before(&self, frames: &Frames) {
        let depth = frames.all.len();
        let Some(place) = frames.all.last().and_then(|frame| frame.place.as_ref()) else {
            return;
        };
        let reason = match self.going.get() {
            _ if self.shared.pause.swap(false, Ordering::Relaxed) => "pause",
            Going::Entry => "entry",
            Going::In => "step",
            Going::Over(most) if depth <= most => "step",
            _ if self.breaks(place, frames) => "breakpoint",
            _ => return,
        };
        self.stop(frames, json!({ "reason": reason }));
    }

    fn failed(&self, frames: &Frames, message: &str) {
        let in_handler = frames.all.iter().any(|frame| frame.handler.is_some());
        let wanted = match in_handler {
            true => &self.shared.stop_at_failure,
            false => &self.shared.stop_at_end,
        };
        if wanted.load(Ordering::Relaxed) {
            self.stop(
                frames,
                json!({ "reason": "exception", "description": "Could not finish", "text": message }),
            );
        }
    }
}

impl Stepper {
    /// Whether a breakpoint stands at `place`, and what it asks holds.
    fn breaks(&self, place: &Place, frames: &Frames) -> bool {
        let revision = self.shared.revision.load(Ordering::Acquire);
        let mut files = self.files.borrow_mut();
        let name = Path::new(&place.source.origin().file);
        if !files
            .get(name)
            .is_some_and(|file| file.revision == revision)
        {
            let file = self.file(place, revision, files.remove(name));
            files.insert(name.to_path_buf(), file);
        }
        let Some(stop) = files.get(name).and_then(|file| file.stops.get(&place.at)) else {
            return false;
        };
        let Some(condition) = &stop.condition else {
            return true;
        };
        match evaluate(condition, frames, frames.all.len() - 1) {
            Ok(value) => value == Held::Bool(true),
            // Better a stop too many than one that never comes.
            Err(message) => {
                let line = stop.line;
                let said =
                    format!("the condition of line {line} could not be answered: {message}\n");
                self.shared.output("console", &said);
                true
            }
        }
    }

    fn file(&self, place: &Place, revision: u64, known: Option<File>) -> File {
        let (path, starts) = match known {
            Some(file) => (file.path, file.starts),
            None => {
                let origin = place.source.origin();
                let mut starts = HashMap::new();
                for (line, start) in code::debug::starts(&origin.source).unwrap_or_default() {
                    starts.entry(line).or_insert(start);
                }
                (whole(Path::new(&origin.file)), starts)
            }
        };
        let all = self.shared.breakpoints.lock().unwrap();
        let set = all.get(&path).into_iter().flatten();
        let stops = set
            .filter_map(|stop| Some((*starts.get(&stop.line)?, stop.clone())))
            .collect();
        File {
            revision,
            path,
            starts,
            stops,
        }
    }

    /// Stops here, and answers what the editor asks, until it says go on.
    fn stop(&self, frames: &Frames, mut why: Value) {
        why["threadId"] = json!(1);
        why["allThreadsStopped"] = json!(true);
        // Before the word is out: what is asked upon it is for the program.
        self.shared.stopped.store(true, Ordering::Release);
        self.shared.event("stopped", why);
        let mut shown = Shown { groups: Vec::new() };
        let depth = frames.all.len();
        for request in &self.requests {
            let going = match request.command.as_str() {
                "continue" => Going::On,
                "stepIn" => Going::In,
                "next" => Going::Over(depth),
                "stepOut" => Going::Over(depth - 1),
                _ => {
                    match shown.answer(&request, frames) {
                        Ok(body) => self.shared.answer(&request, body),
                        Err(message) => self.shared.refuse(&request, &message, false),
                    }
                    continue;
                }
            };
            self.going.set(going);
            self.shared
                .answer(&request, json!({ "allThreadsContinued": true }));
            return;
        }
    }
}

/// What the editor has been shown at this stop. It asks for the parts of a
/// value by the number of its group, counted from 1.
struct Shown {
    groups: Vec<Group>,
}

enum Group {
    Named(Vec<(String, Held)>),
    Parts(Held),
}

impl Shown {
    fn answer(&mut self, request: &Request, frames: &Frames) -> Result<Value, String> {
        let arguments = &request.arguments;
        match request.command.as_str() {
            "stackTrace" => Ok(stack(arguments, frames)),
            "scopes" => {
                let at = arguments["frameId"].as_u64().unwrap_or(0) as usize;
                self.scopes(at, frames)
            }
            "variables" => {
                let group = arguments["variablesReference"].as_u64().unwrap_or(0) as usize;
                let from = arguments["start"].as_u64().unwrap_or(0) as usize;
                let most = match arguments["count"].as_u64() {
                    None | Some(0) => usize::MAX,
                    Some(count) => count as usize,
                };
                let parts = match group.checked_sub(1).and_then(|at| self.groups.get(at)) {
                    Some(Group::Named(names)) => names.clone(),
                    Some(Group::Parts(value)) => parts(value, from, most),
                    None => return Err("that value is from an earlier stop".into()),
                };
                let shown: Vec<_> = parts
                    .into_iter()
                    .map(|(name, value)| {
                        let mut shown = self.value(value, "value");
                        shown["name"] = json!(name);
                        shown
                    })
                    .collect();
                Ok(json!({ "variables": shown }))
            }
            _ => {
                let asked = arguments["expression"].as_str().unwrap_or("");
                let top = frames.all.len() - 1;
                let at = arguments["frameId"].as_u64().map_or(top, |at| at as usize);
                let value = evaluate(asked, frames, at.min(top))?;
                Ok(self.value(value, "result"))
            }
        }
    }

    /// `value` in a line, under `key`, and the number to ask its parts by.
    fn value(&mut self, value: Held, key: &str) -> Value {
        let mut shown = json!({
            key: short(&value),
            "type": kind(&value),
            "variablesReference": 0,
        });
        let (count, counted) = match &value {
            Held::Array(items) => (items.len(), "indexedVariables"),
            Held::Object(fields) => (fields.iter().count(), "namedVariables"),
            _ => (0, ""),
        };
        if count > 0 {
            self.groups.push(Group::Parts(value));
            shown["variablesReference"] = json!(self.groups.len());
            shown[counted] = json!(count);
        }
        shown
    }

    fn scopes(&mut self, at: usize, frames: &Frames) -> Result<Value, String> {
        let Some(frame) = frames.all.get(at) else {
            return Err("there is no such frame".into());
        };
        let names = frames.names(at);
        let mut scopes = Vec::new();
        let mut scope = |name: &str, hint: &str, group: Group| {
            self.groups.push(group);
            scopes.push(json!({
                "name": name,
                "presentationHint": hint,
                "variablesReference": self.groups.len(),
                "expensive": false,
            }));
        };
        if frame.handler.is_some() {
            scope("Names", "locals", Group::Named(names.own));
        }
        if let Some(particle) = &frame.particle {
            let given = vec![("particle".to_string(), particle.clone())];
            scope("Given", "arguments", Group::Named(given));
        }
        if let Some(emitted) = &frame.emitted {
            let said = vec![
                ("to".to_string(), Held::Str(emitted.to.as_str().into())),
                ("particle".to_string(), emitted.particle.clone()),
                ("answer".to_string(), emitted.answer.clone()),
            ];
            scope("Last emit", "returnValue", Group::Named(said));
        }
        scope("File", "globals", Group::Named(names.file));
        Ok(json!({ "scopes": scopes }))
    }
}

/// The frames, the one that runs now first.
fn stack(arguments: &Value, frames: &Frames) -> Value {
    let from = arguments["startFrame"].as_u64().unwrap_or(0) as usize;
    let most = match arguments["levels"].as_u64() {
        None | Some(0) => usize::MAX,
        Some(levels) => levels as usize,
    };
    let shown: Vec<_> = frames
        .all
        .iter()
        .enumerate()
        .rev()
        .skip(from)
        .take(most)
        .map(|(id, frame)| {
            let mut shown = json!({ "id": id, "line": 0, "column": 0 });
            let mut file = String::new();
            if let Some(place) = &frame.place {
                let path = whole(Path::new(&place.source.origin().file));
                let (line, column) = place.source.line_col(place.at);
                file = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                shown["line"] = json!(line);
                shown["column"] = json!(column);
                shown["source"] = json!({ "name": file, "path": path });
            }
            shown["name"] = json!(frame.handler.as_deref().unwrap_or(&file));
            shown
        })
        .collect();
    json!({ "stackFrames": shown, "totalFrames": frames.all.len() })
}

fn parts(value: &Held, from: usize, most: usize) -> Vec<(String, Held)> {
    match value {
        Held::Array(items) => {
            let numbered = items.iter().enumerate().skip(from).take(most);
            numbered
                .map(|(at, item)| (at.to_string(), item.clone()))
                .collect()
        }
        Held::Object(fields) => {
            let fields = fields.iter().skip(from).take(most);
            fields
                .map(|(name, value)| (name.to_string(), value.clone()))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// What a value is: its class, when it is a particle.
fn kind(value: &Held) -> String {
    match value {
        Held::Number(_) => "Number".into(),
        Held::Str(_) => "String".into(),
        Held::Bool(_) => "Boolean".into(),
        Held::Null => "Null".into(),
        Held::Array(_) => "Array".into(),
        Held::Object(fields) => match fields.iter().find(|(name, _)| *name == "_class") {
            Some((_, Held::Str(class))) => class.to_string(),
            _ => "Object".into(),
        },
    }
}

/// How much of a value fits on its line; the rest is in its parts.
const SHORT: usize = 200;

fn short(value: &Held) -> String {
    // A list of a million is not written out for the first of its characters.
    let written = match value {
        Held::Array(items) if items.len() > SHORT => {
            let first: Vec<_> = items.iter().take(SHORT / 2).cloned().collect();
            spelled(&Held::Array(Rc::new(first)))
        }
        value => spelled(value),
    };
    match written.char_indices().nth(SHORT) {
        Some((at, _)) => format!("{}…", &written[..at]),
        None => written,
    }
}

/// What `asked` is worth to the `at`th frame: any value a program can write
/// with the names it sees. It is worked out beside the program, which goes on
/// as it was.
fn evaluate(asked: &str, frames: &Frames, at: usize) -> Result<Held, String> {
    let written = code::symbols::written(asked).map(|(text, _)| text);
    let asked = written.as_deref().unwrap_or(asked).trim();
    let names = frames.names(at);
    let seen: HashMap<_, _> = names.file.into_iter().chain(names.own).collect();
    let mentioned = mentioned(asked)?;
    // A name alone is most of what is asked, and needs nothing worked out.
    if let Some(value) = seen.get(asked) {
        return Ok(value.clone());
    }
    let mut session = Session::unchecked(&std::env::current_dir().unwrap_or_default());
    for text in types(frames) {
        // One that says what another file's says already is refused, and no
        // loss.
        let _ = session.enter(&text);
    }
    for name in mentioned {
        if let Some(value) = seen.get(&name) {
            // Its type is not held to: what is asked may be what it is.
            session.enter(&format!("{name} ∈ Any = {}", spelled(value)))?;
        }
    }
    match session.enter(asked) {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err("only a value can be asked for here".into()),
        // Its first line: the place is in what was just typed.
        Err(message) => Err(message.lines().next().unwrap_or_default().to_string()),
    }
}

/// The names in `asked`, and those spliced into its texts.
fn mentioned(asked: &str) -> Result<BTreeSet<String>, String> {
    let lexed = code::lexer::tokenize(asked).map_err(|error| error.msg)?;
    let mut names = BTreeSet::new();
    for token in lexed.tokens {
        match token {
            Token::Ident(name) => {
                names.insert(name);
            }
            Token::InterpStr(parts) => {
                names.extend(parts.iter().flat_map(|part| part.names()).map(String::from))
            }
            _ => {}
        }
    }
    Ok(names)
}

/// The program's `type`s, as the files that are running write them.
fn types(frames: &Frames) -> Vec<String> {
    let mut read = HashSet::new();
    let places = frames.all.iter().filter_map(|frame| frame.place.as_ref());
    let origins = places.map(|place| place.source.origin());
    let files = origins.filter(|origin| read.insert(origin.file.clone()));
    files
        .flat_map(|origin| code::debug::types(&origin.source))
        .collect()
}
