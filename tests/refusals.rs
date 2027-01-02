// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What a program is refused for before it runs (`src/verify.rs`): each
//! refusal names its place, and `code check` reports whatever `code run`
//! would refuse.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use code::loader::{load, LinkPolicy, PolicyResolver};

fn code(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run code")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A program written to a directory of its own.
fn written(name: &str, source: &str) -> PathBuf {
    // Numbered, because tests run at once and two may choose one name.
    static WRITTEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nth = WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("code-refusals-{}-{nth}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.code"), source).unwrap();
    dir
}

/// `(code, line, column)` of each diagnostic `code check` prints.
fn checked(dir: &Path) -> Vec<(String, u32, u32)> {
    let out = code(dir, &["check", "main.code"]);
    let report = text(&out.stdout);
    let after = |line: &str, key: &str| {
        let rest = line.split(&format!("\"{key}\": ")).nth(1)?;
        Some(rest.split([',', '}']).next()?.trim_matches('"').to_string())
    };
    let mut found = Vec::new();
    let mut kind = String::new();
    for line in report.lines() {
        if let Some(code) = after(line, "code") {
            kind = code;
        }
        if line.contains("\"location\"") {
            let at = |key| after(line, key).and_then(|n| n.parse().ok()).unwrap_or(0);
            found.push((kind.clone(), at("line"), at("column")));
        }
    }
    assert_eq!(out.status.success(), found.is_empty(), "{report}");
    found
}

/// Every `fail_*` fixture that never starts: `code run` says where, and
/// `code check` refuses it too. One that starts and then fails is not this
/// file's, and neither is a `.a` module, which only a build may link.
#[test]
fn every_refused_fixture_names_its_place_and_is_reported_by_check() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut names: Vec<String> = std::fs::read_dir(&tests)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("fail_") && name.ends_with(".code"))
        .collect();
    names.sort();
    let mut refused = 0;
    let mut wrong = Vec::new();
    for name in names {
        let entry = tests.join(&name).to_string_lossy().into_owned();
        let loaded = load(&entry, &PolicyResolver(LinkPolicy::Any));
        let before = match &loaded {
            Ok(program) => !code::verify::refusals(program).is_empty(),
            Err(_) => true,
        };
        if !before {
            continue;
        }
        refused += 1;
        let run = code(&tests, &["run", "--interpret", &name]);
        let said = text(&run.stderr);
        if run.status.success() || !said.contains("--> ") || !said.trim_end().ends_with('^') {
            wrong.push(format!("{name}: run says no place:\n{said}"));
        }
        let check = code(&tests, &["check", &name]);
        let report = text(&check.stdout);
        let placed = match &loaded {
            // What stops a file being read is one message, place included.
            Err(_) => report.contains("--> "),
            // The one warning is about the modules, not about a line.
            Ok(_) => serde_json::from_str::<serde_json::Value>(&report).is_ok_and(|report| {
                let mut found = report["diagnostics"].as_array().into_iter().flatten();
                found.all(|d| d["severity"] == "warning" || !d["location"].is_null())
            }),
        };
        if check.status.success() || !placed {
            wrong.push(format!("{name}: check says:\n{report}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(refused > 50, "only {refused} fixtures were looked at");
}

/// All of them at once, each where the name is and not where its statement
/// starts, and an undefined name once however often it is used.
#[test]
fn check_reports_every_refusal_at_the_name_it_is_about() {
    let dir = written(
        "many",
        r#"a = missing
b = { absent = 1, x = absent }
c = "text $nobody"
if other = 1
    d = other + 1
A { a ∈ Any, q ∈ Any } =>
    return Answer {
        first = q
        second = valu
        third = valu
    }
value = 3
send A { nowhere = a } to nowhere
emit A { r = value } to base
send A { q = a } to this get value
loop value over [1]
    e = 1
A { z ∈ Object } => return Answer { v = z.valu }
"#,
    );
    let expected = [
        ("undefined-variable", 1, 5),
        ("undefined-variable", 2, 23),
        ("undefined-variable", 3, 5),
        ("undefined-variable", 4, 4),
        ("shadowed-name", 6, 5),
        ("undefined-variable", 9, 18),
        ("unknown-target", 13, 27),
        ("shadowed-name", 15, 30),
        ("shadowed-name", 16, 6),
        ("duplicate-handler", 18, 1),
        // Only what line 15 looks like once `value` is taken for the first.
        ("type-change", 15, 1),
    ];
    let found = checked(&dir);
    assert_eq!(
        found
            .iter()
            .map(|(code, line, column)| (code.as_str(), *line, *column))
            .collect::<Vec<_>>(),
        expected
    );
    let run = text(&code(&dir, &["run", "main.code"]).stderr);
    assert!(
        run.starts_with(
            "error: undefined variable 'missing' [undefined-variable]\n --> main.code:1:5\n"
        ),
        "{run}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A refusal in a linked file names that file; a link that cannot be
/// followed names the `link`; and running and building say the same.
#[test]
fn linked_files_and_links_say_where() {
    let dir = written("linked", "x = 1\nlink \"part.code\"\n");
    let same = |place: &str| {
        let run = code(&dir, &["run", "main.code"]);
        assert!(text(&run.stderr).contains(place), "{}", text(&run.stderr));
        if cfg!(feature = "llvm") {
            let build = code(&dir, &["build", "main.code"]);
            assert_eq!(text(&run.stderr), text(&build.stderr));
        }
        assert!(!code(&dir, &["check", "main.code"]).status.success());
    };
    same("--> main.code:2:1");
    let part = |source: &str| std::fs::write(dir.join("part.code"), source).unwrap();
    part("Part {} =>\n    if 1 = 1\n        return Got { v = x }\n");
    same("--> part.code:3:26");
    part("\nlink \"nowhere.code\"\n");
    same("--> part.code:2:1");
    part("type A = String\n\ntype A = Number\n");
    same("--> part.code:3:1");
    part("Part {} =>\n    return Got { v = 1 }\nPart {} =>\n    return Got { v = 2 }\n");
    same("--> part.code:3:1");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_misspelt_name_comes_with_the_likely_one() {
    let dir = written("suggest", "total = 1\nx = totl + 1\n");
    let report = text(&code(&dir, &["check", "main.code"]).stdout);
    assert!(report.contains("\"suggestion\": \"total\""), "{report}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// `∈` is asked of a type. A variable there was read as a class of its name, so the answer was always false; a type's name in small letters
/// was the same.
#[test]
fn a_variable_after_in_is_refused_where_it_stands() {
    for (name, source, at, says) in [
        (
            "in",
            "xs = [3]\na = 3 ∈ xs\n",
            ":2:9",
            "'xs' is not a type —",
        ),
        (
            "not-in",
            "xs = [3]\na = 3 ∉ xs\n",
            ":2:9",
            "'xs' is not a type —",
        ),
        ("label", "x ∈ number = 5\n", ":1:5", "(try 'Number')"),
        (
            "inside",
            "x ∈ Array of { a ∈ y } = []\n",
            ":1:20",
            "'y' is not",
        ),
    ] {
        let dir = written(name, source);
        for args in [&["run", "main.code"][..], &["check", "main.code"][..]] {
            let out = code(&dir, args);
            let said = text(&out.stdout) + &text(&out.stderr);
            assert!(!out.status.success(), "{name}: {said}");
            assert!(said.contains(says), "{name}: {said}");
            assert!(said.contains(&format!("main.code{at}")), "{name}: {said}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `∈` asks both: a type this file declares, or a class by its name. What is
/// neither here is told from what it is near, and from another file's type.
#[test]
fn a_name_after_in_that_is_no_type_and_no_class_is_told() {
    let r = "link \"lib.code\" as lib\nr = null\n";
    for (name, line, at, says) in [
        ("near", "a = r ∈ Colr", ":3:9", "(try 'Color')"),
        ("near-own", "a ∈ Nubmer = 5", ":3:5", "(try 'Number')"),
        (
            "inside",
            "a = r ∈ Array of Strnig",
            ":3:18",
            "no type and no particle is named 'Strnig' (try 'String')",
        ),
        (
            "elsewhere",
            "a = r ∉ Shape",
            ":3:9",
            "no type is named 'Shape' in this file — lib.code has one",
        ),
        ("is", "a = r is Reply", ":3:7", "'is' is written '∈'"),
        (
            "is-not",
            "a = r is not Reply",
            ":3:7",
            "'is not' is written '∉'",
        ),
    ] {
        let dir = written(name, &format!("{r}{line}\ntype Color = \"red\"\n"));
        std::fs::write(dir.join("lib.code"), "type Shape = { sides ∈ Number }\n").unwrap();
        for args in [
            &["run", "main.code"][..],
            &["build", "main.code"][..],
            &["check", "main.code"][..],
        ] {
            let out = code(&dir, args);
            let said = text(&out.stdout) + &text(&out.stderr);
            assert!(!out.status.success(), "{name}: {said}");
            assert!(said.contains(says), "{name}: {said}");
            if args[0] != "check" {
                assert!(said.contains(&format!("main.code{at}")), "{name}: {said}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Each file's `type` is its own: two files may use one name for two things,
/// and one may be linked by both.
#[test]
fn a_type_belongs_to_the_file_that_writes_it() {
    let dir = written(
        "own-types",
        "link \"map.code\" as map\nlink \"draw.code\" as draw\n\
         type Point = { name ∈ String }\n\
         p ∈ Point = { name = \"Ankara\" }\n\
         assert p ∈ Point\nother ∈ Any = { x = 1 }\nassert other ∉ Point\n\
         send Locate { at = { lat = 1, long = 2 } } to map get l\nassert l.fine\n\
         send Draw { at = { x = 1, y = 2 } } to draw get d\nassert d.fine\n\
",
    );
    std::fs::write(
        dir.join("map.code"),
        "link \"sizes.code\" as sizes\ntype Point = { lat ∈ Number, long ∈ Number }\n\
         Locate { at ∈ Point } =>\n    other ∈ Any = { x = 1, y = 2 }\n    return Located { fine = at ∈ Point and other ∉ Point }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("draw.code"),
        "Draw { at ∈ Point } =>\n    return Drawn { fine = at ∈ Point }\n\
         type Point = { x ∈ Number, y ∈ Number }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("sizes.code"),
        "type Point = 1 ∪ 2\nassert 1 ∈ Point\n",
    )
    .unwrap();
    let out = code(&dir, &["run", "main.code"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let out = code(&dir, &["build", "main.code", "-o", "main"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let out = std::process::Command::new(dir.join("main"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    // The file's own type is asked of what comes in while it runs, too.
    let passed = "link \"draw.code\" as draw\n\
         Pass { it ∈ Any } =>\n    send Draw { at = it } to draw get drawn\n    return drawn\n\
         send Pass { it = { x = 1 } } to this get refused\n\
         assert refused ∈ Exception\n";
    std::fs::write(dir.join("late.code"), passed).unwrap();
    let out = code(&dir, &["run", "--no-check", "late.code"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    // A refusal says whose it is when the name is not enough.
    std::fs::write(
        dir.join("main.code"),
        "type Point = { name ∈ String }\nlink \"draw.code\" as draw\nsend Draw { at = 5 } to draw\n",
    )
    .unwrap();
    let said = report(&dir);
    assert!(said.contains("draw.code"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The report as text, with every place in it on its own line.
fn report(dir: &Path) -> String {
    text(&code(dir, &["check", "main.code"]).stdout)
}

/// "Handlers first, state below" is how many people lay a file out.
#[test]
fn a_name_declared_below_its_use_says_so() {
    let dir = written(
        "below",
        "Add { n ∈ Number } =>\n    total += n\n    return Added { total = total }\n\ntotal = 0\nsend Add { n = 2 } to this get r\n",
    );
    let run = text(&code(&dir, &["run", "main.code"]).stderr);
    assert!(
        run.starts_with(
            "error: undefined variable 'total' — it is declared on line 5, below this handler — a \
             handler sees the top-level names above it, so move the declaration above the handler"
        ),
        "{run}"
    );
    let said = report(&dir);
    assert!(
        said.contains("\"declared_at\": {\"file\": \"main.code\", \"line\": 5, \"column\": 1,"),
        "{said}"
    );
    std::fs::remove_dir_all(dir).unwrap();

    let dir = written("below-top", "x = y\ny = 2\n");
    let run = text(&code(&dir, &["run", "main.code"]).stderr);
    assert!(
        run.contains("declared on line 2, below this — a name"),
        "{run}"
    );
    std::fs::remove_dir_all(dir).unwrap();

    // In another file it cannot be seen wherever it stands.
    let dir = written("elsewhere", "link \"part.code\"\nx = there\n");
    std::fs::write(dir.join("part.code"), "there = 1\n").unwrap();
    let run = text(&code(&dir, &["run", "main.code"]).stderr);
    assert!(
        run.contains("is declared in part.code; this use cannot see it"),
        "{run}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A program that cannot be read says where as data, like any other.
#[test]
fn a_file_that_cannot_be_read_has_a_location() {
    for (name, main, place) in [
        (
            "parse",
            "x = 1\ny = 2 +\n",
            r#"{"file": "main.code", "line": 2, "column": 8, "end_line": 2, "end_column": 8}"#,
        ),
        (
            "lex",
            "x = 1 ~ 2\n",
            r#"{"file": "main.code", "line": 1, "column": 7, "end_line": 1, "end_column": 8}"#,
        ),
        (
            "nowhere",
            "x = 1\nlink \"nowhere.code\"\n",
            r#"{"file": "main.code", "line": 2, "column": 1, "end_line": 2, "end_column": 2}"#,
        ),
        (
            "inside",
            "link \"part.code\"\n",
            r#"{"file": "part.code", "line": 1, "column": 5, "end_line": 1, "end_column": 5}"#,
        ),
    ] {
        let dir = written(name, main);
        std::fs::write(dir.join("part.code"), "x = \n").unwrap();
        let said = report(&dir);
        assert!(said.contains("\"code\": \"load-error\""), "{said}");
        assert!(said.contains(&format!("\"location\": {place}")), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// What is there twice is named in both places, the second as the mistake.
#[test]
fn a_second_definition_names_the_first() {
    let dir = written(
        "twice",
        "link \"part.code\"\ntype T = Number\nSame =>\n    return B\n\nSame =>\n    return C\n\ntype T = String\n",
    );
    std::fs::write(dir.join("part.code"), "Same =>\n    return A\n").unwrap();
    let said = report(&dir);
    for words in [
        "only one handler per class in a file (the first is at main.code:3)",
        "\"declared_at\": {\"file\": \"main.code\", \"line\": 3, \"column\": 1,",
        "type 'T' is defined twice in one file — one of them needs another name (the first is at main.code:2)",
        "\"declared_at\": {\"file\": \"main.code\", \"line\": 2, \"column\": 1,",
    ] {
        assert!(said.contains(words), "{words}\n{said}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// What a module answers is in its manifest, and is followed like a
/// handler's: which classes, and of one class its fields and their labels.
#[test]
fn what_a_module_never_answers_is_told() {
    let head = "link \"box.so\" as store\nsend Put { n = 1 } to store get r\n\
                send Look { n = 1 } to store get seen\n";
    let manifest = r#"{"name":"box","version":"1.2.3","abi_version":2,"platforms":{},
        "capabilities":{"schema_version":2,"handler_contracts":[
        {"name":"Put","fields":[{"wire_name":"n","type":"Number"}],"answers":[{"name":"PutResult",
         "fields":[{"wire_name":"value","type":"Number"},{"wire_name":"note","type":"String ∪ Null"}]}]},
        {"name":"Look","fields":[{"wire_name":"n","type":"Number"}],"answers":[
         {"name":"Seen","fields":[],"other_fields":true},{"name":"Unseen","fields":[],"other_fields":true}]}]}}"#;
    let dir = written("module-answers", head);
    std::fs::write(dir.join("box.so"), "never opened").unwrap();
    std::fs::write(dir.join("box.json"), manifest).unwrap();
    for (lines, says) in [
        ("assert r ∈ PutResult and r.value + 1 = 2", ""),
        ("if seen ∈ Exception, x = seen.message", ""),
        (
            "if r ∈ Exception, x = r.message",
            "straight under `send … get r`",
        ),
        ("if seen ∈ Unseen, x = seen.anything", ""),
        (
            "x = r ∈ PutRseult",
            "'r' is never PutRseult here (try 'PutResult')",
        ),
        ("x = seen ∈ Other", "all it can be is Seen ∪ Unseen"),
        ("x = r.valeu", "'r' never has a field 'valeu' (try 'value')"),
        (
            "x = \"$r.valeu\"",
            "'r' never has a field 'valeu' (try 'value')",
        ),
        (
            "x = r.note + \"!\"",
            "'r.note' ∈ String ∪ Null may be null here",
        ),
        ("x = r.value ∈ String", "'r.value' is never String here"),
        ("x ∈ String = r.value", "expects String"),
    ] {
        std::fs::write(dir.join("main.code"), format!("{head}{lines}\n")).unwrap();
        let said = report(&dir);
        match says {
            "" => assert!(said.contains("\"diagnostics\": []"), "{lines}: {said}"),
            _ => assert!(said.contains(says), "{lines}: {said}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// How an editor on Windows saves a file changes nothing of the program: a
/// text over several lines is the same text, and the mark at the start of the
/// file is not read. `code format` writes the one way a file is laid out.
#[test]
fn a_file_saved_on_windows_is_the_same_program() {
    let source = "\u{feff}text = \"one\r\ntwo\"\r\nassert text = \"one\\ntwo\"\r\n\
                  assert \"a\\r\\nb\" ≠ \"a\\nb\"\r\n";
    let dir = written("windows", source);
    let out = code(&dir, &["run", "main.code"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let out = code(&dir, &["format", "main.code"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let laid_out = std::fs::read_to_string(dir.join("main.code")).unwrap();
    assert!(!laid_out.contains(['\r', '\u{feff}']), "{laid_out:?}");
}

/// A character nobody sees is named by its number.
#[test]
fn a_character_that_cannot_be_seen_is_told_by_its_number() {
    for (source, number) in [
        ("x\u{200b} = 1\n", "U+200B"),
        ("cafe\u{301} = 1\n", "U+0301"),
        ("x = 1 | a\0b\n", "U+0000"),
        ("x = 1 | a\u{2066}b\n", "U+2066"),
    ] {
        let dir = written("unseen", source);
        let out = code(&dir, &["run", "main.code"]);
        let told = text(&out.stderr);
        assert!(!out.status.success() && told.contains(number), "{told}");
    }
}

/// `t += 1` with no `t` above is told of as that, and not as a `t` below.
#[test]
fn a_name_its_own_line_is_the_first_to_give_is_not_said_to_be_below() {
    for source in ["t += 1\n", "t = t + 1\n"] {
        let dir = written("first", source);
        let told = text(&code(&dir, &["run", "main.code"]).stderr);
        assert!(told.contains("the first to name it"), "{told}");
    }
}
