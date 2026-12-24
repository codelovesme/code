// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The two backends must report the same failure identically — message and
//! source location both.
//!
//! This is not a style rule. Since phase 2 a module's failure comes back as
//! `Exception { source, message, innerException }`, and since phase 4 the
//! language's own failures do too — so `message` is an ordinary string a
//! program can read, compare, print, or return. Two backends disagreeing
//! about it is a difference in what a program *computes*, not in what a user
//! sees on stderr.
//!
//! Nothing else catches it. `run_language_tests.rs` compares only pass/fail,
//! and a fixture that asserted a message would simply fail in one mode
//! instead of reporting a divergence. Module messages are safe by
//! construction — the same `.so` runs under both modes — so everything here
//! is a *language-level* failure, which is the only kind with two independent
//! implementations: `interpreter.rs` in Rust and `runtime.c` in C.
//!
//! Before this existed, seven of nine message pairs had drifted. The two that
//! had not were exactly the two carrying a "must match interpreter.rs
//! exactly" comment — the discipline worked, it just had no way to be
//! enforced.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Every language-level runtime failure that produces a message, one per
/// site in `runtime.c` that can `fail`. Compile-time refusals (an undefined
/// name, a parse error) are deliberately absent: they never reach a runtime
/// at all, so there is only one implementation to disagree with.
///
/// Each program is written to fail at the *top level*, where the message
/// reaches stderr in both modes. The same text is what a handler-level
/// failure puts in `Exception.message` — it comes from the same `fail` call.
const CASES: &[(&str, &str)] = &[
    ("add", "x = 1 + true\n"),
    (
        "append_interpolation",
        "n = 2\ns ∈ Any = { x = 1 }\ns += \"$n\"\n",
    ),
    ("sub", "x = 1 - \"a\"\n"),
    ("mul", "x = true * 2\n"),
    ("div", "x = 1 / \"a\"\n"),
    ("div_zero", "n = 0\nx = 1 / n\n"),
    ("compare_lt", "x = 1 < \"a\"\n"),
    ("compare_ge", "x = \"a\" ≥ 1\n"),
    ("compare_texts_lt", "x = \"a\" < \"b\"\n"),
    ("compare_texts_ge", "a = \"a\"\nx = a ≥ a\n"),
    ("negate", "x = 0 - 1\ny = -\"a\"\n"),
    ("not", "x = not 1\n"),
    ("and", "x = true and 1\n"),
    ("or", "x = false or 1\n"),
    ("if_condition", "if 1\n    a = 1\n"),
    // The same failures where an operand is held in a variable, or both are
    // literals: these take the compiler's in-line paths (ticket 113), which
    // must leave every failure to the runtime function that words it.
    ("div_zero_literal", "x = 1 / 0\n"),
    // Too large, and which of two failures in one expression is told.
    ("too_large", "a = 10\nloop\n    a = a * a\n"),
    (
        "too_large_then_zero",
        "a = 10\nz = 0\nloop i over [1, 2, 3, 4, 5, 6, 7, 8]\n    a = a * a\nx = (a * a) / z\n",
    ),
    (
        "too_large_then_text",
        "a = 10\nt = \"a\"\nloop i over [1, 2, 3, 4, 5, 6, 7, 8]\n    a = a * a\nx = a * a * t\n",
    ),
    (
        "text_then_too_large",
        "a = 10\nt = \"a\"\nloop i over [1, 2, 3, 4, 5, 6, 7, 8]\n    a = a * a\nx = t * (a * a)\n",
    ),
    (
        "too_large_on_the_right_of_text",
        "a = 10\nloop i over [1, 2, 3, 4, 5, 6, 7, 8]\n    a = a * a\nx = \"n\" + (a * a)\n",
    ),
    (
        "too_large_into_text",
        "a = 10\ns = \"n\"\nloop i over [1, 2, 3, 4, 5, 6, 7, 8]\n    a = a * a\ns += a * a\n",
    ),
    ("mul_held_text", "a = \"a\"\nb = 2\nx = b * a\n"),
    ("sub_held_bool", "a = 1\nx = a - (a = 1)\n"),
    ("compare_held", "a = \"a\"\nb = 1\nx = b ≤ a\n"),
    ("negate_held_null", "a = null\nx = -a\n"),
    ("not_held_number", "a = 1\nx = not a\n"),
    ("if_held_text", "a = \"yes\"\nif a\n    b = 1\n"),
    ("and_held_number", "a = 1\nx = (a = 1) and a\n"),
    ("assert_type", "assert 1\n"),
    ("assert_failed", "assert 1 = 2\n"),
    ("loop_operand", "loop x over 5\n    assert true\n"),
    ("field_on_non_object", "a = 1\nb = a.name\n"),
    // Nested failures: the location is the innermost statement that failed,
    // and both backends have to find the same one, in each of the versions a
    // compiled loop has.
    (
        "nested_in_loop",
        "xs = [1, 2]\nloop x over xs\n    assert x = 1\n",
    ),
    ("nested_in_if", "a = 1\nif a = 1\n    assert a = 2\n"),
    (
        "nested_in_bare_loop",
        "i = 0\nloop\n    i += 1\n    if i > 3\n        i = i - \"a\"\n",
    ),
    (
        "nested_in_fast_loop",
        "xs ∈ Any = [1, 2, \"a\"]\nn = 0\nloop x over xs\n    n += 1\n    n = n * x\n",
    ),
    (
        "nested_condition",
        "xs = [1, 0]\nloop x over xs\n    y = 1\n    if 1 / x > 0\n        y = 2\n",
    ),
    (
        "nested_loop_operand",
        "a = 1\nif a = 1\n    b = 2\n    loop x over b\n        a = x\n",
    ),
    ("nested_on_one_line", "a = 1\nif a = 1, assert a = 2\n"),
    (
        "after_a_nested_body",
        "xs = [1, 2]\nloop x over xs\n    if x = 2\n        y = x\n    assert x = 1\n",
    ),
    (
        "after_a_handler_that_failed",
        "Bad { x } =>\n    return { _class = \"R\", v = 1 - x }\n\nemit Bad { x = \"a\" } to this get r\nassert r is not Exception\n",
    ),
    ("index_non_container", "a = 1\nb = a[0]\n"),
    // No element is ever at a fraction, whatever reads it.
    ("index_fraction", "xs = [1, 2]\nx = xs[1.5]\n"),
    ("index_fraction_negative", "xs = []\nn = -1 / 3\nx = xs[n]\n"),
    ("index_fraction_in_text", "x = \"héllo\"[1.5]\n"),
    (
        "index_fraction_operand",
        "xs = [1, 2]\nn = 1 / 2\nx = xs[n] + 1\n",
    ),
    (
        "index_fraction_in_a_loop",
        "xs = [1, 2, 3]\nsum = 0\nn = 0\nloop\n    if n > 2\n        break\n    sum += \
         xs[n]\n    n += 0.5\n",
    ),
    ("index_fraction_of_a_part", "o = { xs = [[1], [2]] }\nx = o.xs[0.5][0]\n"),
    ("grow_at_fraction", "xs = [1, 2]\nxs[0.5] += 1\n"),
    ("grow_list_at_fraction", "xs = [[1], [2]]\nxs[0.5] += [1]\n"),
    // Nor does a range start or end at one, by whatever road it is cut.
    ("range_from_fraction", "xs = [1, 2]\nx = xs[0.5, 2)\n"),
    ("range_to_fraction", "xs = [1, 2]\nx = xs[0, 1.5)\n"),
    ("range_negative_fraction", "xs = []\nx = xs[-0.5, 2)\n"),
    ("range_fraction_to_end", "xs = [1, 2]\nx = xs[0.5, length)\n"),
    ("range_fraction_in_text", "x = \"héllo\"[0.5, 2.5)\n"),
    ("range_fraction_in_a_join", "s = \"héllo\"\nx = \"a\" + s[0, 2.5) + \"b\"\n"),
    ("range_fraction_to_end_in_a_join", "s = \"héllo\"\nx = \"a\" + s[1.5, length) + \"b\"\n"),
    ("range_fraction_cut_in_place", "xs = [1, 2, 3]\nxs = xs[0, length / 2)\n"),
    ("range_to_fraction_closed", "xs = [1, 2]\nx = xs[0, 0.5]\n"),
    ("range_two_wrong_bounds", "xs = [1, 2]\nx = xs[0.5, \"a\")\n"),
    ("emit_non_particle", "emit 5 to core get r\n"),
    ("emit_missing_class", "emit { value = 1 } to core get r\n"),
    ("set_part_of_number", "a = 1\na.x = 2\n"),
    ("set_part_of_text", "a = \"abc\"\na[0] = \"x\"\n"),
    ("set_past_the_end", "xs = [1, 2]\nxs[2] = 3\n"),
    ("set_fraction_index", "xs = [1, 2]\nxs[0.5] = 3\n"),
    ("set_array_by_text", "xs = [1, 2]\nxs.first = 3\n"),
    ("set_object_by_number", "o = { a = 1 }\no[0] = 3\n"),
    ("set_inside_missing", "o = { a = 1 }\no.b.c = 3\n"),
    ("set_inside_null", "o = { a = null }\no.a.c = 3\n"),
    ("field_operand_on_number", "a = 1\nb = a.x + 1\n"),
    ("index_operand_on_number", "a = 1\nb = a[0] < 2\n"),
    ("field_chain_on_null", "o = { a = null }\nb = o.a.b = 1\n"),
    ("slice_self_bad_bound", "xs = [1, 2]\nxs = xs[\"a\", 1)\n"),
    ("slice_self_of_number", "n = 5\nn = n[0, 1)\n"),
    ("text_slice_bad_start", "s = \"héllo\"\nx = s[true, 2)\n"),
    ("text_slice_bad_end", "s = \"héllo\"\nx = s[0, false)\n"),
    ("length_on_number", "n ∈ Any = 3\nx = n[length]\n"),
    (
        "likely_number_is_null_times",
        "o = { x = 1 }\no.x = null\nb = o.x * 2\n",
    ),
    (
        "likely_number_is_null_plus",
        "o = { x = 1 }\no.x = null\nb = o.x + o.x\n",
    ),
    (
        "likely_element_is_null",
        "xs = [1, 2]\nxs[0] = null\nb = xs[0] < 3\n",
    ),
    // `Length`'s operand message is not here for the same reason
    // `code_check_particle`'s is not: since core answers with an Exception
    // rather than unwinding its caller, it no longer fails at the top level.
    // `emit_length_bad_operand_is_exception.code` asserts it in full under
    // both backends instead.
    // `code_check_particle`'s message is the one failure that *cannot* be
    // provoked at the top level: a handler returning a non-particle is a
    // failure of that frame, so since phase 4 it comes back as an Exception
    // and the program carries on. It is pinned instead by
    // `handler_return_non_particle_is_exception.code`, which asserts the
    // message in full and runs under both backends — the same guarantee this
    // file gives, reached the other way round.
];

/// All of it, location block included.
///
/// This compared only the first line until 2026-08-28, because `code run`
/// followed the message with a `--> file:line:col` block the compiled
/// backend had no equivalent for. It has one now
/// (`docs/todo/runtime-error-locations.md`), so the whole report is
/// compared — which also makes this the test that the locations agree, line
/// and column and caret alike, not just that they both exist.
fn report_of(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr).trim_end().to_string()
}

fn interpreted(name: &str, path: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("--interpret")
        .arg("--no-check")
        .arg(path)
        .output()
        .expect("run `code run` subprocess");
    assert!(
        !output.status.success(),
        "{name}: expected this program to fail under `code run`, but it ran. Every case \
         here must fail at the *top level*: a failure inside a handler is an Exception \
         value now, and the program carries on."
    );
    report_of(&output.stderr)
}

fn compiled(name: &str, path: &Path, exe: &Path, release: bool) -> String {
    code::compile_file(path, code::BuildTarget::Exe, exe, release)
        .unwrap_or_else(|e| panic!("{name}: expected this to compile — the failure is meant to be a runtime one, not a compile-time one: {e}"));
    let output = Command::new(exe).output().expect("run compiled binary");
    assert!(
        !output.status.success(),
        "{name}: expected the compiled binary to fail, but it exited 0"
    );
    report_of(&output.stderr)
}

fn indent(text: &str) -> String {
    text.lines()
        .map(|l| format!("      {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn both_backends_word_every_runtime_failure_identically() {
    let dir: PathBuf = std::env::temp_dir().join(format!("code-msg-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test directory");

    let mut mismatches = Vec::new();
    for (name, src) in CASES {
        let path = dir.join(format!("{name}.code"));
        std::fs::write(&path, src).expect("write case");
        let run = interpreted(name, &path);
        for release in [false, true] {
            let build = compiled(name, &path, &dir.join(name), release);
            if run != build {
                mismatches.push(format!(
                    "  {name} (release={release})\n    interpret:\n{}\n    build:\n{}",
                    indent(&run),
                    indent(&build)
                ));
            }
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        mismatches.is_empty(),
        "the two backends word {} failure(s) differently. `Exception.message` is a \
         value a program can read, so this is a behavioural difference, not a cosmetic \
         one:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
