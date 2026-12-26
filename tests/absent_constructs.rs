// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! What this language answers when someone reaches for a construct it does
//! not have.
//!
//! The `fail_absent_*.code` fixtures prove those programs are refused. They
//! cannot prove *how*, and refusal was never the problem: `fn average(xs)`
//! was already refused, with a message about a missing `=` that sent the
//! reader looking for a typo in an assignment they had not written. So the
//! wording is the thing under test here, and it is only meaningful as a
//! whole-run check — delete the `absent_construct` arm and every fixture
//! still passes.
//!
//! See `docs/todo/errors-for-absent-constructs.md`.

/// Runs `src` with no module story (`link` is refused) — the same entry
/// point `tests/error_locations.rs` uses, for the same reasons: no file on
/// disk, no LLVM.
fn error_from(src: &str) -> String {
    code::run_source(src).expect_err("expected this program to fail")
}

/// Every spelling of "define a function" answers by saying there are none,
/// and shows the shape that replaces them.
#[test]
fn reaching_for_a_function_is_answered_with_handlers() {
    for src in [
        "fn average(xs) {\n}\n",
        "def average(xs) {\n}\n",
        "func average(xs) {\n}\n",
        "fun average(xs) {\n}\n",
        "function average(xs) {\n}\n",
        "lambda average(xs) {\n}\n",
    ] {
        let err = error_from(src);
        assert!(
            err.contains("there are no functions"),
            "expected the functions message for {src:?}, got:\n{err}"
        );
        assert!(
            err.contains("=>") && err.contains("emit"),
            "the message should show the handler shape and how to reach it; got:\n{err}"
        );
    }
}

#[test]
fn reaching_for_a_loop_keyword_names_the_loop_that_exists() {
    let err = error_from("i = 0\nwhile i < 3 {\n    i = i + 1\n}\n");
    assert!(err.contains("there is no `while`"), "{err}");
    assert!(
        err.contains("bare `loop`"),
        "should name the shape; got:\n{err}"
    );

    for src in ["for x in [1, 2] {\n}\n", "foreach x in [1, 2] {\n}\n"] {
        let err = error_from(src);
        assert!(err.contains("there is no `for`"), "{err}");
        assert!(
            err.contains("loop item over container"),
            "should name the shape; got:\n{err}"
        );
    }
}

/// `else` used to be the one that did not start a statement: the `}` it
/// followed had already closed the `if` body, so it was answered from
/// `expect_end_of_statement`. With a block ending at a dedent instead, it
/// starts a line like any other word, and is answered with the rest of them.
#[test]
fn else_is_answered_where_it_actually_lands() {
    let err = error_from("if true\n    a = 1\nelse\n    a = 2\n");
    assert!(err.contains("there is no `else`"), "{err}");
    assert!(
        err.contains("second `if`"),
        "should say what to write instead; got:\n{err}"
    );
}

#[test]
fn print_import_and_type_declarations_are_answered_too() {
    let err = error_from("print \"hello\"\n");
    assert!(err.contains("there is no print statement"), "{err}");
    assert!(
        err.contains("console"),
        "should point at the module; got:\n{err}"
    );

    let err = error_from("import \"foo\"\n");
    assert!(err.contains("there is no `import`"), "{err}");
    assert!(err.contains("link"), "should name `link`; got:\n{err}");

    let err = error_from("class Point {\n}\n");
    assert!(err.contains("there are no class declarations"), "{err}");
    assert!(
        err.contains("type Name ="),
        "should name `type`; got:\n{err}"
    );
}

/// Each names the page that shows the familiar form beside its Code, at the
/// part about that form.
#[test]
fn each_points_at_its_part_of_the_guide() {
    let guide = include_str!("../docs/reference/from-another-language.md");
    let headings = guide.lines().filter_map(|line| line.strip_prefix("## "));
    let parts: Vec<String> = headings
        .map(|heading| {
            let plain = heading.to_lowercase().replace(['`', ','], "");
            plain.replace(' ', "-")
        })
        .collect();
    for word in [
        "function", "else", "let", "export", "while", "for", "try", "class", "import", "print",
    ] {
        let err = error_from(&format!("{word} thing\n"));
        let (_, part) = err
            .split_once("/reference/from-another-language.html#")
            .unwrap_or_else(|| panic!("`{word}` names no page:\n{err}"));
        let part = part.lines().next().unwrap();
        assert!(parts.iter().any(|p| p == part), "no such part: {part}");
    }
}

/// The message points at the word that was typed, not at whatever followed
/// it. `advance` moves `err_pos` past the name before the `=` is demanded,
/// so this is the one thing about these errors that is easy to regress
/// without noticing.
#[test]
fn the_caret_points_at_the_keyword() {
    let err = error_from("fn average(xs) {\n}\n");
    assert!(err.contains(":1:1"), "expected column 1 in:\n{err}");
    assert!(
        err.contains("1 | fn average(xs) {"),
        "expected the source line in:\n{err}"
    );
}

/// None of these words is reserved. They are ordinary identifiers, and the
/// hint fires only where an assignment was expected and did not arrive — so
/// a program that genuinely uses one as a variable is untouched.
#[test]
fn the_words_are_still_ordinary_identifiers() {
    code::run_source("print = 1\nassert print = 1\n").expect("`print` as a name");
    code::run_source("print = 1\nprint = 2\nassert print = 2\n").expect("reassignment");
    code::run_source("print = 1\nprint += 1\nassert print = 2\n").expect("compound");
    code::run_source("for = 1\nfor = 5\nassert for = 5\n").expect("`for` as a name");
    code::run_source("type = \"x\"\nassert type = \"x\"\n").expect("`type` as a name");
}

/// The marker that changed. Anyone with a file written before 1.4.0 meets
/// this first, and the generic answer — `unexpected character '`'`, from
/// somewhere in the middle of the prose — says nothing about what happened.
#[test]
fn an_old_comment_marker_names_the_new_one() {
    // Deliberately full of what real comments contain: backticks and a
    // version number, both of which fail to lex. The message has to come
    // from the marker, not from the text after it.
    let err = error_from("-- a comment with `backticks` and 1.4.0 in it\nassert 1 = 1\n");
    assert!(err.contains("`--` is not a comment"), "{err}");
    assert!(err.contains("`|`"), "should name the marker; got:\n{err}");
    assert!(
        err.contains(":1:1"),
        "should point at the marker; got:\n{err}"
    );

    // Indented too — a comment inside a block is still a comment.
    let err = error_from("if true {\n    -- indented\n    assert 1 = 1\n}\n");
    assert!(err.contains("`--` is not a comment"), "{err}");
}

/// …and nowhere else. `--` stopped being special when the marker moved, and
/// `5--1` is `5 - -1` — the very ambiguity the old marker created. Refusing
/// `--` outright, the way `!` and `;` are refused, would take that with it.
#[test]
fn double_minus_is_still_arithmetic_anywhere_but_a_line_start() {
    code::run_source("n = 5--1\nassert n = 6\n").expect("5--1 is 5 - -1");
    code::run_source("a = 3\nb = 1\nm = a - -b\nassert m = 4\n").expect("a - -b");
    code::run_source("xs = [1, --2]\nassert xs = [1, 2]\n").expect("--2 inside a literal");
}

/// `let` is the newest of these, and the only one removed because the rule
/// it existed for went away rather than because it was never there.
#[test]
fn reaching_for_a_declaration_keyword_says_there_is_one_form() {
    for src in ["let x = 1\n", "var x = 1\n", "const x = 1\n"] {
        let err = error_from(src);
        assert!(
            err.contains("there is no `let`"),
            "expected the declaration message for {src:?}, got:\n{err}"
        );
        assert!(
            err.contains("shadow"),
            "should say why one form is enough; got:\n{err}"
        );
    }
}
