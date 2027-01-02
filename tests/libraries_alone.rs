// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A file with links of its own, built alone to a `.so` and taken elsewhere:
//! it finds its modules where it is, says to its base what it emits there,
//! and is given what its links are of with `use … for`.

#![cfg(feature = "llvm")]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-alone-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn write(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).unwrap();
    fs::write(path, text).unwrap();
}

/// Runs `file` of `dir` both ways. Nothing but what is under `dir` is there
/// for it to link.
fn runs(dir: &Path, file: &str) {
    for interpret in [true, false] {
        let mut command = match interpret {
            true => {
                let mut command = Command::new(env!("CARGO_BIN_EXE_code"));
                command.args(["run", "--interpret"]).arg(dir.join(file));
                command
            }
            false => {
                let out = dir.join("program");
                code::compile_file(&dir.join(file), code::BuildTarget::Exe, &out, false)
                    .unwrap_or_else(|e| panic!("build {file}: {e}"));
                Command::new(out)
            }
        };
        let ran = command
            .env("CODE_TEST", "1")
            .env("CODE_CHECK_LEAKS", "1")
            .env("HOME", dir.join("home"))
            .env_remove("CODE_MODULE_PATH")
            .current_dir(dir)
            .output()
            .expect("run the program");
        assert!(
            ran.status.success(),
            "{file}, interpret {interpret}: {}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
    }
}

const STORE: &str = r#"kept = {}

Save { key ∈ String, value ∈ String } =>
    kept = kept + { "$key" = value }
    return Saved

Fetch { key ∈ String } => return Fetched { value = kept[key], by = "stand-in" }
"#;

const OUTBOX: &str = r#"link "store.code" as db
link "strings/1.0.0/strings.so" as strings
link "timer/1.0.0/timer.so" as clock

rang = 0

Keep { text ∈ String } =>
    send Trim { value = text } to strings get trimmed
    send Save { key = "last", value = trimmed.value } to db
    emit Kept { text = trimmed.value } to base
    return Done

Last =>
    send Fetch { key = "last" } to db get found
    return Was { value = found.value, by = found.by }

Later =>
    send Delay { ms = 1, then = Rang } to clock
    return Done

Rang =>
    rang += 1
    emit Rung { times = rang } to base
    return Done

Count => return Counted { value = rang }
"#;

/// Puts both modules the library links into `modules`, as `version`.
fn install(modules: &Path, version: &str) {
    for name in ["strings", "timer"] {
        let dir = modules.join(name).join(version);
        fs::create_dir_all(&dir).unwrap();
        modules::place(modules::build_so(name), dir.join(format!("{name}.so"))).unwrap();
    }
}

/// Builds the library and takes it to `to`. What it was built from is gone.
fn outbox(dir: &Path, to: &str) {
    let build = dir.join("build");
    write(build.join("store.code"), STORE);
    write(build.join("outbox.code"), OUTBOX);
    install(&build.join(".code/modules"), "1.0.0");
    fs::create_dir_all(dir.join(to)).unwrap();
    let out = dir.join(to).join("outbox.so");
    code::compile_file(
        &build.join("outbox.code"),
        code::BuildTarget::Shared,
        &out,
        false,
    )
    .expect("build the library");
    assert!(out.with_extension("json").is_file());
    fs::remove_dir_all(build).unwrap();
}

/// Every file that links the library hears it, and once the job is done.
const PLAIN: &str = r#"link "../genes/outbox.so" as outbox
link "other.code" as other

heard = []

Kept { text ∈ String } =>
    heard += text
    return Done

Rung { times ∈ Number } =>
    heard += "rung $times"
    return Done

Look =>
    assert heard = ["a"]
    send Read to other get read
    assert read.heard = ["a", "rung none"]
    return Done

send Keep { text = "  a " } to outbox
assert heard = []
send Last to outbox get { value, by }
assert value = "a"
assert by = "stand-in"
emit Look
send Later to outbox
loop
    if heard[1] = "rung 1", break
"#;

const OTHER: &str = r#"link "../genes/outbox.so" as outbox

heard = []

Kept { text ∈ String } =>
    heard += text
    heard += "rung none"
    return Done

Read => return Heard { heard = heard }
"#;

#[test]
fn a_library_finds_its_modules_where_it_is() {
    for (tag, modules, version) in [
        ("beside", "genes", "1.0.0"),
        ("program", "app/.code/modules", "1.0.0"),
        ("later", "app/.code/modules", "1.10.0"),
        ("home", "home/.code/modules", "1.0.0"),
    ] {
        let dir = temp_dir(tag);
        outbox(&dir, "genes");
        install(&dir.join(modules), version);
        write(dir.join("app/main.code"), PLAIN);
        write(dir.join("app/other.code"), OTHER);
        runs(&dir, "app/main.code");
        let _ = fs::remove_dir_all(&dir);
    }

    let dir = temp_dir("nowhere");
    outbox(&dir, "genes");
    write(
        dir.join("main.code"),
        "link \"genes/outbox.so\" as outbox\nsend Last to outbox\n",
    );
    let out = dir.join("program");
    code::compile_file(&dir.join("main.code"), code::BuildTarget::Exe, &out, false)
        .expect("build the program");
    let ran = Command::new(out)
        .env("CODE_TEST", "1")
        .env("HOME", dir.join("home"))
        .env_remove("CODE_MODULE_PATH")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(
        said.contains("cannot find the module 'strings/1.0.0/strings.so' that '"),
        "{said}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_library_is_given_what_its_links_are_of() {
    let dir = temp_dir("given");
    outbox(&dir, "genes");
    install(&dir.join("app/.code/modules"), "1.0.0");
    write(
        dir.join("app/store.code"),
        r#"saves = 0
last = null

Save { key ∈ String, value ∈ String } =>
    saves += 1
    last = value
    return Saved

Fetch { key ∈ String } => return Fetched { value = last, by = "given $saves" }
"#,
    );
    // The program's own timer, and the library still hears it.
    write(
        dir.join("app/main.code"),
        r#"link "store.code" as store
link "timer/1.0.0/timer.so" as timer
link "../genes/outbox.so" as outbox
    use store for db
    use timer for clock

heard = []

Kept { text ∈ String } =>
    heard += text
    return Done

Rang =>
    heard += "rang here"
    return Done

Rung { times ∈ Number } =>
    heard += "rung $times"
    return Done

send Keep { text = " b " } to outbox
send Keep { text = " c " } to outbox
send Last to outbox get { value, by }
assert value = "c"
assert by = "given 2"
send Later to outbox
loop
    if heard[2] = "rung 1", break
assert heard = ["b", "c", "rung 1"]
send Delay { ms = 1, then = Rang } to timer
loop
    if heard[3] = "rang here", break
send Count to outbox get count
assert count.value = 1
"#,
    );
    runs(&dir, "app/main.code");

    let refused = |link: &str, why: &str| {
        write(
            dir.join("app/refused.code"),
            &format!("link \"other.code\" as other\n{link}\nsend Last to outbox\n"),
        );
        let out = dir.join("program");
        let file = dir.join("app/refused.code");
        let error = code::compile_file(&file, code::BuildTarget::Exe, &out, false).unwrap_err();
        assert!(error.contains(why), "{error}");
    };
    write(dir.join("app/other.code"), "Read => return Done\n");
    refused(
        "link \"../genes/outbox.so\" as outbox\n    use other for db",
        "'outbox.so' sends it Fetch, Save, which it does not handle",
    );
    refused(
        "link \"../genes/outbox.so\" as outbox\n    use other for store",
        "'outbox.so' links nothing as 'store': it links clock, db, strings",
    );
    refused(
        "link \"../genes/outbox.so\" as outbox\n    use later for db\nlink \"store.code\" as later",
        "'later' is not linked yet here: link it further up",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// What is given answers as what it stands for would, or it is a failure.
#[test]
fn what_is_given_is_held_to_what_it_stands_for() {
    let dir = temp_dir("held");
    write(
        dir.join("numbers.code"),
        "Next => return Number1 { value = 1 }\n",
    );
    write(
        dir.join("counts.code"),
        "link \"numbers.code\" as numbers\n\nTwice =>\n    send Next to numbers get next\n    \
         return Counted { value = next.value + next.value }\n",
    );
    code::compile_file(
        &dir.join("counts.code"),
        code::BuildTarget::Shared,
        &dir.join("counts.so"),
        false,
    )
    .expect("build the library");
    write(
        dir.join("words.code"),
        "Next => return Number1 { value = \"one\" }\n",
    );
    write(
        dir.join("main.code"),
        r#"link "words.code" as words
link "counts.so" as counts
    use words for numbers

why = ""

Ask =>
    send Twice to counts get counted
    if counted ∈ Exception
        why = counted.message
    return Done

send Ask to this
assert why = "'Next' of module 'numbers' says it answers 'value' ∈ Number, and did not"
"#,
    );
    runs(&dir, "main.code");
    let _ = fs::remove_dir_all(&dir);
}

/// An archive says to its base what a `.so` does, and so does a library that
/// was linked while the program runs.
#[test]
fn an_archive_and_a_held_library_emit_to_their_base() {
    let dir = temp_dir("base");
    write(
        dir.join("bell.code"),
        "Ring { by ∈ String } =>\n    emit Rang { by = by } to base\n    emit Inside to base\n    \
         return Done\n",
    );
    write(
        dir.join("horn.code"),
        "Blow =>\n    emit Rang { by = \"horn\" } to base\n    return Done\n",
    );
    for (file, target) in [
        ("bell.so", code::BuildTarget::Shared),
        ("bell.a", code::BuildTarget::Static),
        ("horn.a", code::BuildTarget::Static),
    ] {
        let source = dir.join(file).with_extension("code");
        code::compile_file(&source, target, &dir.join(file), false).expect("build the library");
    }
    let hears = "heard = []\n\nRang { by ∈ String } =>\n    heard += by\n    return Done\n\n";
    write(
        dir.join("archive.code"),
        &format!(
            "link \"bell.a\" as bell\nlink \"horn.a\" as horn\n\n{hears}\
             Look =>\n    assert heard = [\"bell\", \"horn\"]\n    return Done\n\n\
             send Ring {{ by = \"bell\" }} to bell\nsend Blow to horn\nemit Look\n"
        ),
    );
    let out = dir.join("archive");
    code::compile_file(
        &dir.join("archive.code"),
        code::BuildTarget::Exe,
        &out,
        false,
    )
    .expect("build the program");
    let ran = Command::new(out).env("CODE_TEST", "1").output().unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    write(
        dir.join("held.code"),
        &format!(
            "{hears}Open =>\n    link \"./bell.so\" as bell\n    link \"./bell.so\" as same\n    \
             send Ring {{ by = \"held\" }} to same\n    unlink bell\n    unlink same\n    \
             return Done\n\nLook =>\n    assert heard = [\"held\"]\n    return Done\n\n\
             send Open to this\nemit Look\n"
        ),
    );
    runs(&dir, "held.code");
    let _ = fs::remove_dir_all(&dir);
}
