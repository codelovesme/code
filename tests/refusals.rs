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
    let dir = std::env::temp_dir().join(format!("code-refusals-{}-{name}", std::process::id()));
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
        ("type-change", 7, 5),
    ];
    let mut found = checked(&dir);
    found.retain(|(code, ..)| code != "unknown-field");
    assert_eq!(
        found
            .iter()
            .map(|(code, line, column)| (code.as_str(), *line, *column))
            .collect::<Vec<_>>(),
        expected
    );
    let run = text(&code(&dir, &["run", "main.code"]).stderr);
    assert!(
        run.starts_with("error: undefined variable 'missing'\n --> main.code:1:5\n"),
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
