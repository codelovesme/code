// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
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
A { a, q } =>
    return Answer {
        first = q
        second = valu
        third = valu
    }
value = 3
emit A { nowhere = a } to nowhere
emit A { r = value } to base
emit A { value = a } to this get value
loop value over [1]
    e = 1
A { z } => return Answer { v = z.valu }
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
        ("no-base", 14, 25),
        ("shadowed-name", 15, 34),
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
    part("\nlink \"main.code\"\n");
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

/// `∈` asks about a type and `is` about a class: each, given the other's
/// name, says how the other is written.
#[test]
fn each_question_names_the_other_when_it_is_asked_the_wrong_thing() {
    let r = "r = null\n";
    for (name, line, at, says) in [
        ("class", "a = r ∈ Exception", ":2:9", "write `is Exception`"),
        ("not-class", "a = r ∉ Reply", ":2:9", "write `is not Reply`"),
        ("near", "a = r ∈ Colr", ":2:9", "(try 'Color')"),
        (
            "class-label",
            "a ∈ Reply = r",
            ":2:5",
            "`{ _class ∈ \"Reply\", … }`",
        ),
        (
            "inside",
            "a = r ∈ Array of Item",
            ":2:18",
            "no type is named 'Item'",
        ),
        ("type", "a = r is Number", ":2:10", "write `∈ Number`"),
        (
            "not-type",
            "a = r is not Number",
            ":2:14",
            "write `∉ Number`",
        ),
        ("null", "a = r is null", ":2:10", "write `= null`"),
        (
            "variable",
            "a = r is r",
            ":2:10",
            "expected a class after 'is'",
        ),
    ] {
        let dir = written(name, &format!("{r}{line}\ntype Color = \"red\"\n"));
        for args in [
            &["run", "main.code"][..],
            &["build", "main.code"][..],
            &["check", "main.code"][..],
        ] {
            let out = code(&dir, args);
            let said = text(&out.stdout) + &text(&out.stderr);
            let said = said.replace("\\\"", "\"");
            assert!(!out.status.success(), "{name}: {said}");
            assert!(said.contains(says), "{name}: {said}");
            if args[0] != "check" {
                assert!(said.contains(&format!("main.code{at}")), "{name}: {said}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `code check --write-is` rewrites a program from when `∈` asked both.
#[test]
fn an_older_program_is_rewritten() {
    let dir = written(
        "write-is",
        "link \"lib.code\" as lib\ntype Color = \"red\" ∪ \"green\"\n\
         r = Reply { c = \"red\" }   | kept: r ∈ Reply\n\
         g ∈ Reply = r\nassert r ∈ Reply and r ∉ Exception and r.c ∈ Color\n\
         assert r ∈ (Exception ∪ Reply) and \"é $r.c ∈ Reply\" ≠ \"\"\nassert r ∈ Shape\n",
    );
    std::fs::write(
        dir.join("lib.code"),
        "type Shape = Particle\nassert Ready ∈ Ready\nassert Ready ∈ Shape\n",
    )
    .unwrap();
    let out = code(&dir, &["check", "main.code", "--write-is"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("6 place(s) rewritten in 2 file(s)"),
        "{}",
        text(&out.stdout)
    );
    let main = std::fs::read_to_string(dir.join("main.code")).unwrap();
    assert_eq!(
        main,
        "link \"lib.code\" as lib\ntype Color = \"red\" ∪ \"green\"\n\
         r = Reply { c = \"red\" }   | kept: r ∈ Reply\n\
         g ∈ { _class ∈ \"Reply\", … } = r\n\
         assert r is Reply and r is not Exception and r.c ∈ Color\n\
         assert r ∈ ({ _class ∈ \"Exception\", … } ∪ { _class ∈ \"Reply\", … }) \
         and \"é $r.c ∈ Reply\" ≠ \"\"\nassert r ∈ Shape\n"
    );
    let lib = std::fs::read_to_string(dir.join("lib.code")).unwrap();
    assert_eq!(
        lib,
        "type Shape = Particle\nassert Ready is Ready\nassert Ready ∈ Shape\n"
    );
    let out = code(&dir, &["run", "main.code"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let out = code(&dir, &["check", "main.code", "--write-is"]);
    assert!(text(&out.stdout).contains("0 place(s)"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The report as text, with every place in it on its own line.
fn report(dir: &Path) -> String {
    text(&code(dir, &["check", "main.code"]).stdout)
}

/// "Handlers first, state below" is how many people lay a file out (#219).
#[test]
fn a_name_declared_below_its_use_says_so() {
    let dir = written(
        "below",
        "Add { n } =>\n    total += n\n    return Added { total = total }\n\ntotal = 0\nemit Add { n = 2 } to this get r\n",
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

/// A program that cannot be read says where as data, like any other (#220).
#[test]
fn a_file_that_cannot_be_read_has_a_location() {
    for (name, main, place) in [
        (
            "parse",
            "x = 1\ny = (2 +\n",
            r#"{"file": "main.code", "line": 2, "column": 9, "end_line": 2, "end_column": 9}"#,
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
        "link \"part.code\"\ntype T = Number\nSame =>\n    return B\n\ntype T = String\n",
    );
    std::fs::write(dir.join("part.code"), "Same =>\n    return A\n").unwrap();
    let said = report(&dir);
    for words in [
        "only one handler per class (the first is at part.code:1)",
        "\"declared_at\": {\"file\": \"part.code\", \"line\": 1, \"column\": 1,",
        "a type's name is the whole program's (the first is at main.code:2)",
        "\"declared_at\": {\"file\": \"main.code\", \"line\": 2, \"column\": 1,",
    ] {
        assert!(said.contains(words), "{words}\n{said}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
