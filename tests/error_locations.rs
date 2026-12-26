// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! End-to-end guard for error locations: lex and parse errors, wired up in
//! `loader.rs`, and runtime ones, wired up in `interpreter::run_with`.
//! `span.rs`'s own unit tests cover the *rendering* in isolation; these
//! cover that a real run actually goes through it — without them, dropping
//! either `map_err` would silently take error locations away and no test
//! would notice.

/// Runs `src` with no module story (`link` is refused) — the same entry
/// point the wasm playground uses, chosen here because it needs no file on
/// disk and no LLVM.
fn error_from(src: &str) -> String {
    code::run_source(src).expect_err("expected this program to fail")
}

#[test]
fn a_parse_error_carries_line_column_and_a_caret() {
    let err = error_from("a = 1\nb = a +\n");
    assert!(err.contains(":2:"), "expected a line-2 location in:\n{err}");
    assert!(
        err.contains("2 | b = a +"),
        "expected the source line in:\n{err}"
    );
    assert!(err.contains('^'), "expected a caret in:\n{err}");
}

#[test]
fn a_lex_error_carries_a_location_too() {
    let err = error_from("a = 1\nb = @\n");
    assert!(err.contains("unexpected character '@'"), "{err}");
    assert!(
        err.contains(":2:5"),
        "expected the column of `@` in:\n{err}"
    );
}

/// `assert` is the error this whole feature exists for: it is the one
/// runtime message that names nothing at all, and the fixture suite is
/// mostly asserts.
#[test]
fn a_failing_assert_points_at_its_own_line() {
    let err = error_from("a = 1\nassert a = 2\n");
    assert_eq!(
        err,
        "assertion failed\n --> <source>:2:1\n  |\n2 | assert a = 2\n  | ^"
    );
}

/// Every other runtime error goes through the same one place, so naming the
/// thing that went wrong and pointing at it are not alternatives.
///
/// A type mismatch rather than the undefined variable this used to use:
/// since 2026-08-28 `verify::verify_defined` runs before the interpreter
/// starts (see `interpreter::run_with`), so an undefined name never reaches
/// the runtime at all. Operand types still can't be known until the program
/// runs, so this one stays genuinely runtime.
#[test]
fn other_runtime_errors_are_located_too() {
    // `-` is Number-only — unlike `+`, which concatenates when either side
    // is a string.
    let err = error_from("a = 1\nb = a - \"x\"\n");
    assert!(err.contains("cannot apply"), "{err}");
    assert!(
        err.contains(":2:1"),
        "expected a line-2 location in:\n{err}"
    );
}

/// The undefined name that used to be the case above: now refused before a
/// single statement runs, which is what `code build` has always done. Pinned
/// because it is a deliberate change of *when* a program fails, not an
/// accident — and because it is what keeps the two output modes agreeing
/// about which programs fail once a handler body's errors become values.
#[test]
fn an_undefined_name_is_refused_before_the_program_starts() {
    let err = error_from("emit Noisy {} to this\na = q\n");
    assert!(err.contains("undefined variable 'q'"), "{err}");
}

/// A failure inside an `if` or `loop` body points at the statement that
/// failed, however deep it is. One in an `if`'s condition or a loop's
/// iterable belongs to the `if` or the `loop`.
///
/// `tests/message_parity.rs` holds the compiled program to the same lines.
#[test]
fn a_nested_failure_points_at_its_own_line() {
    for (src, place, line) in [
        (
            "xs = [1, 2, 3]\nloop x over xs\n    assert x < 3\n",
            ":3:5",
            "3 |     assert x < 3",
        ),
        (
            "a = 1\nif a = 1\n    b = 2\n    if b = 2\n        b = b - \"x\"\n",
            ":5:9",
            "5 |         b = b - \"x\"",
        ),
        (
            "a = 1\nloop\n    a += 1\n    if a / 0 > 1\n        break\n",
            ":4:5",
            "4 |     if a / 0 > 1",
        ),
        (
            "a = 1\nif a = 1\n    loop x over a\n        a = x\n",
            ":3:5",
            "3 |     loop x over a",
        ),
        ("a = 1\nif a = 1, assert a = 2\n", ":2:11", "2 | if a = 1"),
    ] {
        let err = error_from(src);
        assert!(
            err.contains(place) && err.contains(line),
            "expected {place} and {line:?}:\n{err}"
        );
    }
}

/// A program with no `origin` — one built by hand rather than parsed, as
/// `tests/module_host.rs` does — still errors exactly as it did before.
/// This is the path that keeps `Program::starts` optional rather than
/// load-bearing.
#[test]
fn a_program_without_an_origin_reports_a_bare_message() {
    use code::ast::{Expr, Program, Stmt};

    let program = Program {
        statements: vec![Stmt::Assert(Expr::Bool(false))],
        ..Default::default()
    };
    let err = code::interpreter::run(&program).expect_err("expected this program to fail");
    assert_eq!(err, "assertion failed");
}

/// A linked file's failure points into that file, not at the `link`.
#[test]
fn a_failure_inside_a_linked_module_points_into_the_module() {
    use std::fs;

    let dir = std::env::temp_dir().join(format!("code-error-loc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    fs::write(dir.join("m.code"), "k = 1\nassert k = 2\n").expect("write module");
    let entry = dir.join("entry.code");
    fs::write(&entry, "before = 1\nlink \"m.code\" as m\n").expect("write entry");

    let run = code::run_file(&entry).expect_err("expected this program to fail");
    let exe = dir.join("entry");
    code::compile_file(&entry, code::BuildTarget::Exe, &exe, false).expect("compile entry");
    let output = std::process::Command::new(&exe).output().expect("run it");
    let built = String::from_utf8_lossy(&output.stderr).into_owned();
    for err in [run, built] {
        assert!(
            err.contains("assertion failed")
                && err.contains("m.code:2:1")
                && err.contains("2 | assert k = 2"),
            "expected the module's own line, got:\n{err}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The six kind names are refused as particle classes, and the refusal has
/// to *say* how to ask the question instead — which means naming the
/// membership operator, which was spelled `is` until 2026-08-29.
///
/// `tests/fail_kind_as_class.code` already covers that this program is
/// refused, but a fixture only checks pass or fail, so the wording of the
/// one message the rule exists to deliver went unread by anything. It had
/// drifted: the rename reached the operator everywhere it is *parsed* and
/// missed the sentence explaining it.
#[test]
fn refusing_a_kind_as_a_class_names_the_operator_by_its_current_spelling() {
    let err = error_from("emit Number { value = 1 } to core get r\n");
    assert!(
        err.contains("'Number' is one of the six value kinds"),
        "expected the kind-as-class refusal, got:\n{err}"
    );
    assert!(
        err.contains("`∈ Number` asks what kind a value is"),
        "the refusal should spell the operator `∈`, got:\n{err}"
    );
}

/// A parse error names what it found the way the program writes it, never
/// by the compiler's own token names (`LBrace`, `Newline`, `Ident("e3")`).
#[test]
fn parse_errors_name_what_they_found_as_written() {
    for (src, found) in [
        ("x = 1\nif x = 1 { y = 2 }\n", "found '{'"),
        ("x = 1 +\n", "found the end of the line"),
        ("x = [1, 2,]\n", "found ']'"),
        ("x = 2 ** 3\n", "found '*'"),
        ("x = 1\n  y = 2\n", "found an indented line"),
    ] {
        let err = error_from(src);
        assert!(err.contains(found), "{src:?}: {err}");
    }
    for written in ["1e3", "0x10", "1_000"] {
        let err = error_from(&format!("x = {written}\n"));
        assert!(
            err.contains(&format!("'{written}' is not a number here")),
            "{err}"
        );
    }
}

/// Every pass after the parser walks the tree recursively, so a program
/// nested past the parser's limit is refused with a message instead of
/// ending one of them with a stack overflow (found by fuzzing, 2026-12-14:
/// 4,000 brackets or 20,000 chained `+` aborted the process). Just inside
/// the limit still runs.
#[test]
fn nesting_past_the_limit_is_refused_not_a_crash() {
    for deep in [
        format!("x = {}1{}", "(".repeat(5000), ")".repeat(5000)),
        format!("x = {}{}", "[".repeat(5000), "]".repeat(5000)),
        format!("x = 1{}", " + 1".repeat(50_000)),
        format!("x = {}1", "-".repeat(5000)),
        format!("x = [1]\ny = x{}", "[0]".repeat(5000)),
    ] {
        let err = error_from(&deep);
        assert!(err.contains("nested more than 128 levels deep"), "{err}");
    }
    let fine = format!(
        "x = {}1{}\ny = {}{}\nassert x = 1\n",
        "(".repeat(120),
        ")".repeat(120),
        "[".repeat(120),
        "]".repeat(120)
    );
    code::run_source(&fine).expect("120 levels still run");
}
