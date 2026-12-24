// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Exercise the real stdio server, not a mock analysis callback.
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};
use tower_lsp::lsp_types::Url;

struct Client {
    child: Child,
    input: ChildStdin,
    messages: Receiver<Value>,
    asked: i64,
}

impl Client {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_code-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if output.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("Content-Length: ") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                if output.read_exact(&mut body).is_err() {
                    return;
                }
                if sender.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Self {
            child,
            input,
            messages,
            asked: 100,
        }
    }

    /// One that is ready, with `file` open.
    fn editing(file: &str) -> Self {
        let mut client = Self::start();
        client.send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}),
        );
        client.until(|v| v["id"] == 1);
        client.send(json!({"jsonrpc":"2.0","method":"initialized","params":{}}));
        client.open(file, "");
        client
    }

    fn send(&mut self, message: Value) {
        let body = serde_json::to_vec(&message).unwrap();
        write!(self.input, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
        self.input.write_all(&body).unwrap();
        self.input.flush().unwrap();
    }

    fn until(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let mut seen = Vec::new();
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(15))
                .unwrap_or_else(|error| panic!("server response: {error}; received {seen:?}"));
            if predicate(&message) {
                return message;
            }
            seen.push(message);
        }
    }

    fn diagnostics(&self, uri: &str, version: Option<i64>, contains: Option<&str>) -> Vec<Value> {
        let notification = self.until(|value| {
            value["method"] == "textDocument/publishDiagnostics"
                && value["params"]["uri"] == uri
                && value["params"]["version"].as_i64() == version
                && value["params"]["diagnostics"]
                    .as_array()
                    .is_some_and(|diagnostics| {
                        contains.map_or(diagnostics.is_empty(), |part| {
                            diagnostics
                                .iter()
                                .any(|d| d["message"].as_str().unwrap().contains(part))
                        })
                    })
        });
        notification["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.send(json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"code","version":1,"text":text}}}));
    }

    fn change(&mut self, uri: &str, version: i64, text: &str) {
        self.send(json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}}));
    }

    /// The answer to one request about the place `‸` marks in `text`, which
    /// becomes what `uri` holds.
    fn ask(&mut self, method: &str, uri: &str, marked: &str, more: Value) -> Value {
        let (before, after) = marked.split_once('‸').expect("a marked place");
        self.asked += 1;
        self.change(uri, self.asked, &format!("{before}{after}"));
        let line = before.matches('\n').count();
        let character = before.rsplit('\n').next().unwrap().encode_utf16().count();
        let mut params =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        for (name, value) in more.as_object().unwrap() {
            params[name] = value.clone();
        }
        let id = self.asked;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":format!("textDocument/{method}"),"params":params}));
        self.until(|v| v["id"] == id)
    }

    /// What is offered at the marked place, as it is put in, in order.
    fn offered(&mut self, uri: &str, marked: &str) -> Vec<String> {
        let answer = self.ask("completion", uri, marked, json!({}));
        let mut items = answer["result"].as_array().cloned().unwrap_or_default();
        items.sort_by_key(|item| item["sortText"].as_str().unwrap_or("").to_string());
        let text = |item: &Value| {
            item["insertText"]
                .as_str()
                .or(item["label"].as_str())
                .unwrap()
                .to_string()
        };
        items.iter().map(text).collect()
    }

    fn hover(&mut self, uri: &str, marked: &str) -> String {
        let answer = self.ask("hover", uri, marked, json!({}));
        answer["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    /// `file:line` of each place answered, lines from 1.
    fn places(&mut self, method: &str, uri: &str, marked: &str) -> Vec<String> {
        let more = json!({"context":{"includeDeclaration":true}});
        let answer = self.ask(method, uri, marked, more);
        let mut places: Vec<_> = answer["result"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .map(|place| {
                let file = place["uri"].as_str().unwrap().rsplit('/').next().unwrap();
                format!(
                    "{file}:{}",
                    place["range"]["start"]["line"].as_u64().unwrap() + 1
                )
            })
            .collect();
        places.sort();
        places
    }

    /// The file after a rename at the marked place and how many files change,
    /// or why there is none.
    fn renamed(&mut self, uri: &str, marked: &str, to: &str) -> Result<(String, usize), String> {
        let answer = self.ask("rename", uri, marked, json!({"newName":to}));
        if let Some(message) = answer["error"]["message"].as_str() {
            return Err(message.to_string());
        }
        let changes = answer["result"]["changes"].as_object().unwrap();
        let mut lines: Vec<Vec<u16>> = marked
            .replace('‸', "")
            .split('\n')
            .map(|line| line.encode_utf16().collect())
            .collect();
        let mut edits = changes[uri].as_array().unwrap().clone();
        edits.sort_by_key(|e| std::cmp::Reverse(e["range"]["start"]["character"].as_u64()));
        for edit in &edits {
            let at = |end: &str, part: &str| edit["range"][end][part].as_u64().unwrap() as usize;
            assert_eq!(at("start", "line"), at("end", "line"));
            let text = edit["newText"].as_str().unwrap().encode_utf16();
            lines[at("start", "line")]
                .splice(at("start", "character")..at("end", "character"), text);
        }
        let lines: Vec<_> = lines
            .iter()
            .map(|line| String::from_utf16_lossy(line))
            .collect();
        Ok((lines.join("\n"), changes.len()))
    }

    fn close(&mut self, uri: &str) {
        self.send(json!({"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Project(PathBuf);
impl Project {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("code-lsp-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn uri(&self, file: &str) -> String {
        Url::from_file_path(self.0.join(file)).unwrap().to_string()
    }
    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn editor_checks_unsaved_programs_without_running_them() {
    let project = Project::new("protocol");
    let mut client = Client::start();
    client.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}));
    let init = client.until(|v| v["id"] == 1);
    assert_eq!(
        init["result"]["capabilities"]["documentFormattingProvider"],
        true
    );
    assert!(init["result"]["capabilities"]["semanticTokensProvider"].is_object());
    assert_eq!(
        init["result"]["capabilities"]["textDocumentSync"]["change"],
        1
    );
    client.send(json!({"jsonrpc":"2.0","method":"initialized","params":{}}));

    let file = project.uri("scratch.code");
    client.open(&file, "assert missing_name = 1\n");
    let errors = client.diagnostics(&file, Some(1), Some("undefined variable 'missing_name'"));
    assert_eq!(errors[0]["range"]["start"]["line"], 0);
    client.change(&file, 2, "assert 1 = 1\n");
    client.diagnostics(&file, Some(2), None);

    client.change(&file, 3, "Greet { who ∈ String } => return Greeting { value = who }\nport ∈ Number = \"oops\"\nemit Grete { who = \"Ada\" } to this\nemit Greet { woh = \"Ada\" } to this\n");
    let errors = client.diagnostics(&file, Some(3), Some("expects Number"));
    for code in ["type-mismatch", "unknown-handler", "missing-field"] {
        assert!(errors.iter().any(|d| d["code"] == code), "{errors:?}");
    }
    assert!(errors
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("try 'Greet'")));

    let unicode = "face = \"🙂\", port ∈ Number = \"oops\"\n";
    client.change(&file, 4, unicode);
    let errors = client.diagnostics(&file, Some(4), Some("expects Number"));
    assert_eq!(
        errors[0]["range"]["start"]["character"],
        "face = \"🙂\", ".encode_utf16().count()
    );
    client.change(&file, 5, "x=1\n");
    client.diagnostics(&file, Some(5), None);
    // A delayed older notification must not overwrite the newer buffer.
    client.change(&file, 4, "assert stale_name\n");
    client.send(json!({"jsonrpc":"2.0","id":2,"method":"textDocument/formatting","params":{"textDocument":{"uri":file},"options":{"tabSize":4,"insertSpaces":true}}}));
    let formatting = client.until(|v| v["id"] == 2);
    assert_eq!(formatting["result"][0]["newText"], "x = 1\n");
    client.send(json!({"jsonrpc":"2.0","id":3,"method":"textDocument/semanticTokens/full","params":{"textDocument":{"uri":file}}}));
    assert!(!client.until(|v| v["id"] == 3)["result"]["data"]
        .as_array()
        .unwrap()
        .is_empty());
    client.close(&file);
    client.diagnostics(&file, None, None);

    project.write(
        "helper.code",
        "private = 9\nRespond => return Reply { value = 1 }\n",
    );
    let view_text = "Render =>\n    emit Respond to this get reply\n    return reply\n";
    project.write("view.code", view_text);
    project.write("opaque.a", "not an archive; inspecting it would fail");
    let main_text = "link \"helper.code\"\nlink \"view.code\"\nlink \"opaque.a\" as plugin\nemit Work to plugin\nassert false\nloop\n    continue\n";
    project.write("main.code", main_text);
    let main = project.uri("main.code");
    let view = project.uri("view.code");
    let helper = project.uri("helper.code");
    client.open(&main, main_text);
    // The assertion, endless loop and fake archive prove this does not run or
    // load native code. Static checks still finish and keep dynamic sends valid.
    client.diagnostics(&main, Some(1), None);
    client.open(&view, view_text);
    client.diagnostics(&view, Some(1), None);
    client.change(&view, 2, "Render => return Reply { value = private }\n");
    let errors = client.diagnostics(&view, Some(2), Some("undefined variable 'private'"));
    assert!(errors
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("helper.code")));
    client.change(&view, 3, view_text);
    client.diagnostics(&view, Some(3), None);
    client.open(&helper, "Other => return Reply { value = 2 }\n");
    client.diagnostics(&view, Some(3), Some("no handler named 'Respond'"));
    client.close(&helper); // Reverts to disk's Respond handler for the importer.
    client.diagnostics(&view, Some(3), None);
    client.change(&view, 4, "fn example()\n");
    client.diagnostics(&view, Some(4), Some("there are no functions"));
    client.change(&view, 5, view_text);
    client.diagnostics(&view, Some(5), None);

    // A change in a closed dependency is picked up when the entry is saved.
    project.write("helper.code", "Other => return Reply\n");
    client.send(json!({"jsonrpc":"2.0","method":"textDocument/didSave","params":{"textDocument":{"uri":main}}}));
    client.diagnostics(&view, Some(5), Some("no handler named 'Respond'"));
    project.write("helper.code", "Respond => return Reply\n");
    client.close(&main);
    client.diagnostics(&view, Some(5), None);
    client.close(&view);
    client.diagnostics(&view, None, None);

    let untitled = "untitled:code-lsp-new-file";
    client.open(untitled, "assert unbound = 1\n");
    client.diagnostics(untitled, Some(1), Some("undefined variable 'unbound'"));
    client.close(untitled);
    client.diagnostics(untitled, None, None);
    client.send(json!({"jsonrpc":"2.0","id":4,"method":"shutdown","params":null}));
    client.until(|v| v["id"] == 4);
}

/// A program of two files, and a module with a manifest beside it.
fn shop() -> (Project, String) {
    let project = Project::new(&format!(
        "shop-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    project.write("arrays.so", "never opened");
    project.write(
        "arrays.json",
        r#"{"name":"arrays","version":"1.0.0","abi_version":1,"platforms":{},"capabilities":{"schema_version":1,"handler_contracts":[{"name":"Length","fields":[{"wire_name":"value","type":"Array"}],"result_class":"LengthResult","result_fields":[{"wire_name":"value","type":"Number"}]},{"name":"Join","fields":[{"wire_name":"value","type":"Array"},{"wire_name":"separator","type":"String"}]}]}}"#,
    );
    project.write(
        "prices.code",
        "| What a thing costs.\nPrice { item ∈ Item, count ∈ Number } =>\n    return Cost { total = item.price * count, item = item }\n",
    );
    project.write("main.code", "");
    let main = project.uri("main.code");
    (project, main)
}

static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const HEAD: &str = "link \"arrays.so\" as arrays\nlink \"prices.code\"\ntype Item = { name ∈ String, price ∈ Number }\npear = { name = \"pear\", price = 2 }\n";

fn has(offered: &[String], wanted: &[&str]) {
    for name in wanted {
        assert!(
            offered.iter().any(|o| o == name),
            "no '{name}' in {offered:?}"
        );
    }
}

fn has_not(offered: &[String], unwanted: &[&str]) {
    for name in unwanted {
        assert!(
            !offered.iter().any(|o| o == name),
            "'{name}' in {offered:?}"
        );
    }
}

#[test]
fn completion_offers_what_can_be_written() {
    let (_project, main) = shop();
    let mut client = Client::editing(&main);
    let mut at = |text: &str| client.offered(&main, &format!("{HEAD}{text}"));

    let names = at("Buy { many } =>\n    x = 1\n    y = ‸\n");
    has(
        &names,
        &["pear", "many", "x", "arrays", "Price", "Item", "true"],
    );
    has_not(&names, &["emit", "y"]);
    has_not(
        &at("Buy { many } =>\n    x = 1\n‸"),
        &["many", "x", "return"],
    );
    // A handler sees the names of its file wherever they stand.
    has(&at("Buy =>\n    y = ‸\nlate = 1\n"), &["late"]);
    has(&at("Buy { many } =>\n    ‸\n"), &["many", "emit", "return"]);
    has_not(&at("Buy { many } => return many\nz = ‸\n"), &["many"]);

    // What is sent, and to whom.
    let sent = at("emit ‸\n");
    has(&sent, &["Price", "Length", "Join", "Timestamp"]);
    let theirs = at("emit L‸ to arrays\n");
    has(&theirs, &["Length", "Join"]);
    has_not(&theirs, &["Price"]);
    assert_eq!(at("emit Length { value = [1] } to ‸\n")[0], "arrays");
    assert_eq!(at("emit Price { count = 1 } to ‸\n")[0], "this");

    // Fields: of a handler's particle, of a module's, of an answer.
    assert_eq!(at("emit Price { ‸ } to this\n"), ["item = ", "count = "]);
    assert_eq!(at("emit Price { count = 1, i‸ } to this\n"), ["item = "]);
    assert_eq!(
        at("emit Price {\n    count = 1\n    ‸\n} to this\n"),
        ["item = "]
    );
    assert_eq!(
        at("emit Join { value = [], ‸ } to arrays\n"),
        ["separator = "]
    );
    has(&at("emit Price { count = ‸ } to this\n"), &["pear"]);
    assert_eq!(
        at("emit Price { count = 1 } to this get { ‸ }\n"),
        ["total", "item"]
    );
    assert_eq!(
        at("emit Length { value = [] } to arrays get { ‸ }\n"),
        ["value"]
    );
    assert_eq!(at("x = pear.‸\n"), ["name", "price"]);
    assert_eq!(at("if pear.‸\n    x = 1\n"), ["name", "price"]);
    assert_eq!(
        at("emit Length { value = [] } to arrays get n\nm = n.‸\n"),
        ["value"]
    );

    // A type goes there; nothing goes where a name is made up, or in prose.
    let labels = at("n ∈ ‸\n");
    has(&labels, &["Number", "Item", "Array"]);
    has_not(&labels, &["pear"]);
    for nothing in [
        "x = \"‸\"\n",
        "x = 1 | p‸\n",
        "loop ‸\n",
        "New { ‸ } => return 1\n",
    ] {
        assert!(at(nothing).is_empty(), "{nothing}");
    }
}

/// A space asks by itself where one thing goes, and nowhere else.
#[test]
fn a_space_asks_only_where_one_thing_goes() {
    let (_project, main) = shop();
    let mut client = Client::editing(&main);
    let mut at = |text: &str| {
        let more = json!({"context":{"triggerKind":2,"triggerCharacter":" "}});
        let answer = client.ask("completion", &main, &format!("{HEAD}{text}"), more);
        answer["result"].as_array().map_or(0, Vec::len)
    };
    for one in [
        "emit ‸\n",
        "n ∈ ‸\n",
        "emit Price { ‸ } to this\n",
        "emit Price to ‸\n",
    ] {
        assert!(at(one) > 0, "{one}");
    }
    for many in ["x = ‸\n", "x = [1, ‸]\n", "x = pear ‸\n", "x = { ‸ }\n"] {
        assert_eq!(at(many), 0, "{many}");
    }
}

#[test]
fn hover_says_what_is_known() {
    let (_project, main) = shop();
    let mut client = Client::editing(&main);
    let mut at = |text: &str| client.hover(&main, &format!("{HEAD}{text}"));
    let price = at("emit Pri‸ce { count = 1 } to this\n");
    assert!(
        price.contains("Price { item ∈ Item, count ∈ Number }"),
        "{price}"
    );
    assert!(price.contains("What a thing costs."), "{price}");
    let length = at("emit Len‸gth { value = [] } to arrays\n");
    assert!(
        length.contains("Length { value ∈ Array } → LengthResult { value ∈ Number }"),
        "{length}"
    );
    assert!(length.contains("module `arrays`"), "{length}");
    assert!(at("emit Length { val‸ue = [] } to arrays\n").contains("value ∈ Array"));
    assert!(at("emit Price { cou‸nt = 1 } to this\n").contains("count ∈ Number"));
    assert!(at("x = [1, 2]\ny = x‸\n").contains("x ∈ Array of Number"));
    assert!(at("x = pea‸r\n").contains("pear ∈ { name ∈ String, price ∈ Number }"));
    assert!(at("emit Length { value = [] } to arrays get n‸\n").contains("n ∈ LengthResult"));
    assert!(at("emit Length { value = [] } to arra‸ys\n").contains("Takes `Length`, `Join`."));
    assert!(at("x ∈ It‸em = pear\n").contains("type Item = { name ∈ String, price ∈ Number }"));
    assert_eq!(at("x = 1 ‸+ 2\n"), "");
}

#[test]
fn a_name_is_found_where_it_is_given_and_used() {
    let (_project, main) = shop();
    let mut client = Client::editing(&main);
    let mut at = |method: &str, text: &str| client.places(method, &main, &format!("{HEAD}{text}"));
    assert_eq!(
        at("definition", "emit Pri‸ce { count = 1 } to this\n"),
        ["prices.code:2"]
    );
    assert_eq!(
        at("definition", "emit Price { co‸unt = 1 } to this\n"),
        ["prices.code:2"]
    );
    assert_eq!(at("definition", "x = pe‸ar\n"), ["main.code:4"]);
    assert_eq!(at("definition", "x ∈ It‸em = pear\n"), ["main.code:3"]);
    assert_eq!(
        at("definition", "emit Len‸gth { value = [] } to arrays\n"),
        ["main.code:1"]
    );
    assert_eq!(
        client.places("definition", &main, "link \"pri‸ces.code\"\n"),
        ["prices.code:1"]
    );

    let mut at = |text: &str| client.places("references", &main, &format!("{HEAD}{text}"));
    let twice = "x = pear\nGo { by } =>\n    pear.price = by\n    return Went { text = \"$pear.name\", by = by }\n";
    assert_eq!(
        at(&twice.replacen("pear", "pe‸ar", 1)),
        ["main.code:4", "main.code:5", "main.code:7", "main.code:8"]
    );
    assert_eq!(
        at("emit Pri‸ce { count = 1 } to this\nemit Price to this get c\n"),
        ["main.code:5", "main.code:6", "prices.code:2"]
    );
    assert_eq!(
        at("emit Price { cou‸nt = 1 } to this\nPriced { count } => return count\n"),
        ["main.code:5", "prices.code:2"]
    );
}

#[test]
fn renaming_changes_every_place_or_none() {
    let (project, main) = shop();
    let mut client = Client::editing(&main);

    // A variable, in the texts it is spliced into too.
    let (text, files) = client
        .renamed(
            &main,
            "pe‸ar = 1\nGo => return \"🙂 $pear and pear\"\nx = pear\n",
            "plum",
        )
        .unwrap();
    assert_eq!(
        text,
        "plum = 1\nGo => return \"🙂 $plum and pear\"\nx = plum\n"
    );
    assert_eq!(files, 1);
    // One named by a field keeps the field.
    let taken = "Go { by ∈ Number } => return b‸y + 1\nemit Go { by = 1 } to this get { value }\n";
    assert_eq!(
        client.renamed(&main, taken, "step").unwrap().0,
        "Go { by ∈ Number as step } => return step + 1\nemit Go { by = 1 } to this get { value }\n"
    );
    // The field itself, wherever it is given and taken.
    let field = "Go { by ∈ Number, far as x } => return by + x\nemit Go { b‸y = 1, far = 2 } to this\nother = { by = 3 }\n";
    assert_eq!(
        client.renamed(&main, field, "step").unwrap().0,
        "Go { step ∈ Number, far as x } => return step + x\nemit Go { step = 1, far = 2 } to this\nother = { by = 3 }\n"
    );
    let far = "Go { far as x } => return x\nemit Go { fa‸r = 2 } to this\n";
    assert_eq!(
        client.renamed(&main, far, "near").unwrap().0,
        "Go { near as x } => return x\nemit Go { near = 2 } to this\n"
    );
    // One nobody here sends is its sender's to name.
    assert_eq!(
        client
            .renamed(&main, "Click { a‸t } => return at\n", "place")
            .unwrap()
            .0,
        "Click { at as place } => return place\n"
    );
    // A handler, across the program's files.
    let sent = format!("{HEAD}emit Pri‸ce {{ item = pear }} to this get c\nassert c is Price\n");
    let (text, files) = client.renamed(&main, &sent, "Quote").unwrap();
    assert!(
        text.ends_with("emit Quote { item = pear } to this get c\nassert c is Quote\n"),
        "{text}"
    );
    assert_eq!(files, 2);

    let mut refused = |marked: &str, to: &str, why: &str| {
        let message = client
            .renamed(&main, &format!("{HEAD}{marked}"), to)
            .unwrap_err();
        assert!(message.contains(why), "{message}");
    };
    refused(
        "emit Len‸gth to arrays\n",
        "Size",
        "a particle of the module 'arrays'",
    );
    refused("x = pe‸ar\n", "arrays", "there is a 'arrays' already");
    refused("x = pe‸ar\n", "Plum", "starts with a lowercase letter");
    refused("x = pe‸ar\n", "a b", "'a b' is not a name");
    refused("x = pe‸ar\n", "loop", "'loop' is not a name");
    refused("x ∈ Num‸ber = 1\n", "Count", "a word of the language");
    refused(
        "x = 1\nassert x is Clic‸ked\n",
        "Pressed",
        "nothing in this program makes or takes 'Clicked'",
    );
    refused(
        "emit Pri‸ce to this\nx = \"Price\"\n",
        "Quote",
        "written as a text at main.code:6",
    );
    refused(
        "x = Price { cou‸nt = 1 }\n",
        "many",
        "kept in a value at main.code:5",
    );
    refused("emit Pri‸ce to this\n", "Item", "there is a 'Item' already");

    // An installed file is not the program's to change.
    std::fs::create_dir_all(project.0.join(".code/modules")).unwrap();
    project.write(
        ".code/modules/gene.code",
        "Paint { colour } => return colour\n",
    );
    let message = client.renamed(
        &main,
        "link \"gene\"\nemit Pai‸nt { colour = 1 } to this\n",
        "Draw",
    );
    assert!(message
        .unwrap_err()
        .contains("gene.code, which is an installed file"));
}

#[test]
fn a_file_is_outlined_by_its_handlers_and_types() {
    let (project, _) = shop();
    let file = project.uri("prices.code");
    let mut client = Client::editing(&file);
    let text = "type Size = Number\n\nGrow { by, size } =>\n    return by\n\nStop => return 1\n‸";
    let answer = client.ask("documentSymbol", &file, text, json!({}));
    let symbols: Vec<_> = answer["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| {
            let range = &symbol["range"];
            (
                symbol["name"].as_str().unwrap(),
                symbol["detail"].as_str().unwrap_or(""),
                range["start"]["line"].as_u64().unwrap(),
                range["end"]["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        symbols,
        [
            ("Size", "type", 0, 0),
            ("Grow", "by, size", 2, 3),
            ("Stop", "", 5, 5)
        ]
    );
}

/// The names of a module are the whole program's: one file links it, and the
/// others send to it.
#[test]
fn a_module_is_known_in_the_files_that_do_not_link_it() {
    let (project, main) = shop();
    project.write(
        "main.code",
        "link \"arrays.so\" as arrays\nlink \"prices.code\"\n",
    );
    let prices = project.uri("prices.code");
    let mut client = Client::editing(&prices);
    has(
        &client.offered(&prices, "Go => emit ‸\n"),
        &["Length", "Go"],
    );
    assert_eq!(
        client.offered(&prices, "Go => emit Length { ‸ } to arrays\n"),
        ["value = "]
    );
    let used = "Go => emit Length to arr‸ays\n";
    assert_eq!(
        client.places("references", &prices, used),
        ["main.code:1", "prices.code:1"]
    );
    let _ = main;
}
