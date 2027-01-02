// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The site's lessons do what they say (`site/lessons.json`).
//!
//! A lesson's `project` is followed as its page tells the reader to: the files
//! saved, the changes made, the commands run by `sh`, and what they print
//! compared with what the page says they print. The modules come from a
//! release on disk instead of the published one. A lesson that goes on in the
//! project of the one before finds it as that left it.
//!
//! A lesson's `steps` are programs for the playground; here they run natively,
//! interpreted and built. `site/check_examples.mjs` runs them in the
//! playground's engine.
#![cfg(all(feature = "llvm", feature = "install", target_os = "linux"))]
#[path = "support/modules.rs"]
mod modules;
#[path = "support/registry.rs"]
mod registry;
use serde_json::Value;
use std::{
    fs,
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn lessons() -> Vec<Value> {
    let plan = fs::read_to_string(modules::repo().join("site/lessons.json")).unwrap();
    serde_json::from_str(&plan).unwrap()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("no '{key}' in {value}"))
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn printed(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn temp(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("code-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn every_project_does_what_its_lesson_says() {
    let root = temp("lesson-projects");
    let released = root.join("release");
    for module in ["arrays", "console", "http_server", "json", "strings"] {
        registry::publish(&released, module);
    }
    // The service lesson listens on 8080, which may be taken here.
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port().to_string();
    drop(free);
    let given = |source: &str| {
        fs::read_to_string(modules::repo().join("site/lesson-examples").join(source))
            .unwrap()
            .replace("8080", &port)
    };
    // `cdlvsm code …` as cdlvsm passes it on.
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cli = env!("CARGO_BIN_EXE_code");
    let pass = format!("#!/bin/sh\nshift\nexec '{cli}' \"$@\"\n");
    fs::write(bin.join("cdlvsm"), pass).unwrap();
    fs::set_permissions(bin.join("cdlvsm"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let sh = |dir: &Path, script: &str| {
        Command::new("sh")
            .args(["-euc", &format!("exec 2>&1\n{script}")])
            .current_dir(dir)
            .env("HOME", &root)
            .env("NO_COLOR", "1")
            .env("PATH", &path)
            .env("CODE_MODULE_RELEASE", registry::release(&released))
            .env_remove("CODE_LINK")
            .env_remove("CODE_RUN")
            .output()
            .unwrap()
    };

    let mut wrong = Vec::new();
    for lesson in lessons() {
        let project = &lesson["project"];
        if project.is_null() {
            continue;
        }
        let dir = root.join(text(project, "name"));
        // What a step starts and leaves running belongs to the next one's
        // terminal too.
        let mut before = String::new();
        for step in list(project, "steps") {
            let name = format!("{}, {}", text(&lesson, "id"), text(step, "id"));
            for (path, source) in step["files"].as_object().into_iter().flatten() {
                fs::write(dir.join(path), given(source.as_str().unwrap())).unwrap();
            }
            let edited = step["edit"].is_object().then(|| {
                let edit = &step["edit"];
                let file = dir.join(text(edit, "file"));
                let was = fs::read_to_string(&file).unwrap();
                let find = text(edit, "find");
                assert_eq!(was.matches(find).count(), 1, "{name}: {find}");
                fs::write(&file, was.replace(find, text(edit, "replace"))).unwrap();
                (file, was)
            });
            let script = before.clone() + &given(text(step, "run"));
            if step["keep"] == true {
                before = script;
                continue;
            }
            before.clear();
            let at = if dir.is_dir() { &dir } else { &root };
            let out = sh(at, &script);
            let fails = step["fails"] == true;
            if out.status.success() == fails {
                wrong.push(format!("{name}: {}\n{}", out.status, printed(&out)));
            } else if let Some(output) = step["output"].as_str() {
                if printed(&out) != output {
                    wrong.push(format!("{name} prints\n{}", printed(&out)));
                }
            }
            if let Some((file, was)) = edited {
                fs::write(file, was).unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn every_playground_step_prints_what_its_lesson_says() {
    let root = temp("lesson-steps");
    modules::place(modules::build_so("console"), root.join("console.so")).unwrap();
    for lesson in lessons() {
        for step in list(&lesson, "steps") {
            let example = text(step, "example");
            let source = modules::repo().join(format!("site/examples/{example}.code"));
            // In the playground `console` is the page's; here it is the library.
            let source = fs::read_to_string(source)
                .unwrap()
                .replace("link \"console\"", "link \"console.so\"");
            let mut variants = vec![(source.clone(), text(step, "output"))];
            for edit in list(step, "edits") {
                let edited = source.replace(text(edit, "find"), text(edit, "replace"));
                variants.push((edited, text(edit, "output")));
            }
            for (source, output) in variants {
                fs::write(root.join("main.code"), source).unwrap();
                for how in [&["run", "--interpret"][..], &["run"]] {
                    let out = Command::new(env!("CARGO_BIN_EXE_code"))
                        .args(how)
                        .arg("main.code")
                        .current_dir(&root)
                        .output()
                        .unwrap();
                    assert_eq!(printed(&out), output, "{example} {how:?}: {out:?}");
                }
            }
        }
    }
    fs::remove_dir_all(root).unwrap();
}
