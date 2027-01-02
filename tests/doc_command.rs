// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code doc`: a project's handlers, or a module's, as a page.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-doc-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("lib")).expect("create test directory");
    dir
}

fn code(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run code")
}

fn page(dir: &Path, args: &[&str]) -> String {
    let out = code(dir, &[&["doc", "-o", "-"], args].concat());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    String::from_utf8(out.stdout).expect("a page is text")
}

/// Each of `wanted` is there, one after another.
fn in_order(page: &str, wanted: &[&str]) {
    let mut from = 0;
    for text in wanted {
        let found = page[from..].find(text);
        from += found.unwrap_or_else(|| panic!("no '{text}' after {from} in\n{page}")) + text.len();
    }
}

#[test]
fn a_project_is_a_page_in_source_order() {
    let dir = temp_dir("project");
    fs::write(
        dir.join("lib/prices.code"),
        "| What it costs, `count` of them.\n|\n| Nothing is < 0.\nPrice { item ∈ Item, count ∈ Number as n } =>\n    \
         if n = 0, return Cost { total = 0 }\n    return Cost { total = item.price * n, item = item }\n\n\
         Apart => return 1\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.code"),
        "link \"lib/prices.code\"\nlink \"lib/more.code\"\n\n| What is sold.\ntype Item = { price ∈ Number }\n\n\
         Zebra =>\n    return null\n\nApple { a ∈ Number, b ∈ Number } =>\n    return Went {}\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/more.code"),
        "link \"prices.code\"\nPrice { item ∈ Any } => return null\n",
    )
    .unwrap();

    let page = page(&dir, &["."]);
    in_order(
        &page,
        &[
            "<p class=\"doc-file\">main.code</p>",
            "<a href=\"#Zebra\">",
            "<a href=\"#Apple\">",
            "<a href=\"#Price\">",
            "<a href=\"#Apart\">",
            "<a href=\"#Price-2\">",
            "<h2>main.code</h2>",
            "type Item = { price ∈ Number }",
            "<p>What is sold.</p>",
            "<section id=\"Zebra\">",
            "<section id=\"Apple\">",
            "Apple { a ∈ Number, b ∈ Number }",
            "Answers <code>Went</code>",
            "<h2>lib/prices.code</h2>",
            "Price { item ∈ Item, count ∈ Number }",
            "<p>What it costs, <code>count</code> of them.</p>",
            "<p>Nothing is &lt; 0.</p>",
            "Answers <code>Cost { total, item }</code>",
            "<h2>lib/more.code</h2>",
            "<section id=\"Price-2\">",
        ],
    );
    // A file that two others link is there once.
    assert_eq!(page.matches("<h2>lib/prices.code</h2>").count(), 1);

    // Written where it says, the same every time.
    let out = code(&dir, &["doc"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "wrote doc.html\n");
    assert_eq!(fs::read_to_string(dir.join("doc.html")).unwrap(), page);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_module_is_a_page_from_its_manifest() {
    let dir = temp_dir("module");
    fs::write(
        dir.join("box.json"),
        r#"{"name":"box","version":"1.2.3","abi_version":2,"setup":"Config","platforms":{},"capabilities":{"schema_version":2,"handler_contracts":[{"name":"Config","comment":"Where it is kept.","fields":[{"wire_name":"path","type":"String"}],"answers":[{"name":"Configured","fields":[]},{"name":"Kept","fields":[]}]},{"name":"Put","fields":[],"other_fields":true,"answers":[{"name":"PutResult","fields":[{"wire_name":"value","type":"Number"}]}],"other_answers":true}]}}"#,
    )
    .unwrap();
    let whole = page(&dir, &["box.json"]);
    in_order(
        &whole,
        &[
            "<!doctype html>",
            "<h1>box</h1>",
            "Version 1.2.3",
            "Config { path ∈ String }",
            "Sent first",
            "<p>Where it is kept.</p>",
            "Answers <code>Configured</code> or <code>Kept</code>",
            "Put { … }",
            "Answers <code>PutResult { value ∈ Number }</code> or any particle",
        ],
    );
    let part = page(&dir, &["box.json", "--fragment"]);
    assert!(part.starts_with("<h1>box</h1>"), "{part}");
    assert!(whole.contains(&part));

    // A project that links it says what it takes.
    fs::write(dir.join("box.so"), "never opened").unwrap();
    fs::write(
        dir.join("main.code"),
        "link \"box.so\" as store\nGo => return 1\n",
    )
    .unwrap();
    in_order(
        &page(&dir, &["main.code"]),
        &[
            "<h1>main</h1>",
            "Linked modules",
            "<strong>store</strong>: <code>Config</code>, <code>Put</code>",
        ],
    );

    // One that says nothing of itself has no page.
    fs::write(
        dir.join("old.json"),
        r#"{"name":"old","version":"1.0.0","abi_version":2,"platforms":{}}"#,
    )
    .unwrap();
    let out = code(&dir, &["doc", "old.json"]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        error.contains("the manifest of 'old' does not say"),
        "{error}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_unknown_argument_is_refused() {
    let dir = temp_dir("arguments");
    for args in [
        &["doc", "--colour"][..],
        &["doc", "a", "b"],
        &["doc", "-o"],
        &["doc", "none.code"],
    ] {
        assert!(!code(&dir, args).status.success(), "{args:?}");
    }
    let _ = fs::remove_dir_all(&dir);
}
