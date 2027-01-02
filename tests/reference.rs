// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What `docs/reference/` and the README show is true: every example runs, in both
//! modes, and does what it is marked as.
//!
//! | Block | What it is |
//! |---|---|
//! | ```` ```code ```` | a whole program: it runs to its end |
//! | ```` ```code fails ```` | one that is refused, or that fails |
//! | ```` ```code times ```` | one that prints how long it took: both modes print the same, but for the numbers |
//! | ```` ```code waits ```` | one that runs until it is stopped: `code check` finds nothing wrong |
//! | ```` ```code name.code ```` | a file the programs after it on the page link |

#[path = "support/modules.rs"]
mod modules;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Example {
    /// `values.md:12`: where its first line is.
    place: String,
    marked: String,
    text: String,
    /// The files above it on the page.
    beside: Vec<(String, String)>,
}

fn pages() -> Vec<PathBuf> {
    let mut pages: Vec<_> = std::fs::read_dir(modules::repo().join("docs/reference"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "md"))
        .collect();
    pages.sort();
    pages.push(modules::repo().join("README.md"));
    pages.push(modules::repo().join("skills/code-language/SKILL.md"));
    assert!(pages.len() > 10, "the reference has moved");
    pages
}

fn examples() -> Vec<Example> {
    let mut examples = Vec::new();
    for page in pages() {
        let name = page.file_name().unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(&page).unwrap();
        let mut beside = Vec::new();
        let mut lines = source.lines().enumerate();
        while let Some((_, line)) = lines.next() {
            let Some(info) = line.strip_prefix("```") else {
                assert!(
                    !line.trim().starts_with("```"),
                    "{name}: an example is not indented"
                );
                continue;
            };
            let mut words = info.split_whitespace();
            let language = words
                .next()
                .unwrap_or_else(|| panic!("{name}: a block has no language"));
            let marked = words.next().unwrap_or("").to_string();
            let mut text = String::new();
            let mut first = 0;
            for (at, line) in lines.by_ref().take_while(|(_, line)| *line != "```") {
                first = if first == 0 { at + 1 } else { first };
                text += line;
                text.push('\n');
            }
            if language != "code" {
                continue;
            }
            if marked.ends_with(".code") {
                beside.push((marked, text));
                continue;
            }
            examples.push(Example {
                place: format!("{name}:{first}"),
                marked,
                text,
                beside: beside.clone(),
            });
        }
    }
    examples
}

fn code(dir: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .args(arguments)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The names of the native modules a program links, `libgreet` apart.
fn linked(text: &str) -> BTreeSet<String> {
    let text = text.replace("link new \"", "link \"");
    let quoted = text.split("link \"").skip(1);
    quoted
        .filter_map(|rest| rest.split('"').next())
        .map(|name| name.trim_end_matches(".so"))
        .filter(|name| modules::repo().join("crates/modules").join(name).is_dir())
        .map(str::to_string)
        .collect()
}

/// What is wrong with an example, if anything is.
fn wrong(example: &Example, dir: &Path) -> Option<String> {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("main.code"), &example.text).unwrap();
    for (name, text) in &example.beside {
        std::fs::write(dir.join(name), text).unwrap();
        let library = format!("lib{}.so", name.trim_end_matches(".code"));
        if example.text.contains(&library) {
            let made = code(dir, &["build", name, "--target", "shared", "-o", &library]);
            assert!(made.status.success(), "{made:?}");
        }
    }
    for name in linked(&example.text) {
        modules::place(modules::build_so(&name), dir.join(format!("{name}.so"))).unwrap();
    }
    let said = |ran: &Output| String::from_utf8_lossy(&ran.stderr).into_owned();
    if example.marked == "waits" {
        let checked = code(dir, &["check", "main.code"]);
        return (!checked.status.success()).then(|| format!("{checked:?}"));
    }
    let succeeds = match example.marked.as_str() {
        "" | "times" => true,
        "fails" => false,
        other => return Some(format!("'{other}' marks nothing")),
    };
    let shown = |ran: &Output| {
        let text = String::from_utf8_lossy(&ran.stdout).into_owned();
        match example.marked.as_str() {
            "times" => text.replace(|c: char| c.is_ascii_digit() || c == '.', ""),
            _ => text,
        }
    };
    let interpreted = code(dir, &["run", "--interpret", "main.code"]);
    if interpreted.status.success() != succeeds {
        return Some(format!("interpreted: {}", said(&interpreted)));
    }
    let program = format!("program{}", std::env::consts::EXE_SUFFIX);
    let built = code(
        dir,
        &["build", "--link", "dynamic", "main.code", "-o", &program],
    );
    let ran = built.status.success().then(|| {
        let mut program = Command::new(dir.join(&program));
        program.current_dir(dir).stdin(Stdio::null());
        program.env("CODE_CHECK_LEAKS", "1").output().unwrap()
    });
    match ran {
        Some(ran) if ran.status.success() != succeeds => Some(format!("built: {}", said(&ran))),
        Some(ran) if shown(&ran) != shown(&interpreted) => Some(format!(
            "they print {:?} and {:?}",
            shown(&interpreted),
            shown(&ran)
        )),
        None if succeeds => Some(format!("not built: {}", said(&built))),
        _ => None,
    }
}

#[test]
fn every_example_does_what_it_says() {
    let examples = examples();
    // One at a time, and before the examples run side by side.
    let modules: BTreeSet<_> = examples.iter().flat_map(|e| linked(&e.text)).collect();
    modules.into_iter().for_each(|name| {
        modules::build_so(&name);
    });
    let root = std::env::temp_dir().join(format!("code-reference-{}", std::process::id()));
    let next = AtomicUsize::new(0);
    let work = || {
        let mut found = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(example) = examples.get(at) else {
                return found;
            };
            if let Some(what) = wrong(example, &root.join(at.to_string())) {
                found.push(format!("{}: {what}", example.place));
            }
        }
    };
    let found: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4).map(|_| scope.spawn(work)).collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    let _ = std::fs::remove_dir_all(root);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn every_module_is_listed() {
    let page = std::fs::read_to_string(modules::repo().join("docs/reference/modules.md")).unwrap();
    let crates = std::fs::read_dir(modules::repo().join("crates/modules")).unwrap();
    let missing: Vec<_> = crates
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.path().join("contract.json").is_file())
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| !page.contains(&format!("`{name}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "not in docs/reference/modules.md: {missing:?}"
    );
}

/// The README's first screen: its program prints what it says, and its install
/// line is the one that the install check runs.
#[test]
fn the_readme_opens_with_what_is_true() {
    let read = |file: &str| std::fs::read_to_string(modules::repo().join(file)).unwrap();
    let readme = read("README.md");
    let block = |start: &str| {
        let from = readme.split_once(start).unwrap().1;
        from.split_once("```").unwrap().0.to_string()
    };
    let install = block("```sh\n");
    assert!(read("docs/reference/install.md").contains(&install));

    let dir = std::env::temp_dir().join(format!("code-readme-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.code"), block("```code\n")).unwrap();
    modules::place(modules::build_so("console"), dir.join("console.so")).unwrap();
    let ran = code(&dir, &["run", "--interpret", "main.code"]);
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), block("```text\n"));
}

/// The site's own examples, the home page's among them, print what the site
/// says they print, interpreted and built.
#[test]
fn the_site_s_examples_print_what_it_says() {
    let site = modules::repo().join("site");
    let demos = std::fs::read_to_string(site.join("demos.json")).unwrap();
    let demos: serde_json::Value = serde_json::from_str(&demos).unwrap();
    let console = modules::build_so("console");
    let root = std::env::temp_dir().join(format!("code-demos-{}", std::process::id()));
    for demo in demos.as_array().unwrap() {
        let name = demo["name"].as_str().unwrap();
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        // In the playground `console` is the page's; here it is the library.
        let source = std::fs::read_to_string(site.join(format!("examples/{name}.code"))).unwrap();
        let source = source.replace("link \"console\"", "link \"console.so\"");
        std::fs::write(dir.join("main.code"), source).unwrap();
        modules::place(&console, dir.join("console.so")).unwrap();
        for how in [&["run", "--interpret"][..], &["run"]] {
            let ran = code(&dir, &[how, &["main.code"]].concat());
            let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
            let said = demo["output"].as_str().unwrap();
            assert_eq!(printed.trim_end(), said, "{name} {how:?}: {ran:?}");
        }
    }
    let _ = std::fs::remove_dir_all(root);
}
