// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! `--target shared|static` produces a module another `.code` program can
//! link — the "format determines content" decision in
//! `docs/todo/build-targets.md`.
//!
//! Everything else about those two targets is covered by
//! `tests/build_targets.rs`, which checks the *container*: a `.so` the
//! dynamic loader accepts, a `.a` holding one member. This file checks the
//! *content*, and the only honest way to do that is to be a consumer: build a
//! module from `.code`, link it from another `.code` program, and let the
//! program's own asserts say whether the values arrived. A module nothing
//! links proves nothing.
//!
//! Both output modes wherever both apply. A `.so` is reachable from `code
//! run` and `code build`; a `.a` only links under `code build` (the
//! interpreter refuses a `Static` link — see `buildonly_` in
//! `tests/run_language_tests.rs`), so its half is compiled only.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The symbol lister. Windows: LLVM's, which reads ARM64 objects as well as
/// x86_64 ones; a MinGW `nm` on PATH reads only x86_64.
const NM: &str = if cfg!(windows) { "llvm-nm" } else { "nm" };

/// A module worth linking: top-level names of every kind, and a handler that
/// reads one and answers.
///
/// None of the names leave the module — a `.code` library has exported no
/// values since `export` was removed — so the point of `items` and `joined`
/// is now the other half: they own heap blocks, and a handler naming
/// `greeting` is what proves a library keeps its whole top-level scope alive
/// behind its one door.
const MODULE_SOURCE: &str = r#"items = [1, 2, 3]
joined = "x" + "y"
n = 42

greeting = "hello "

Greet { who } =>
    return Reply { text = greeting + who }
"#;

/// What a consumer asserts about the module above, whichever way it linked
/// it. `{ext}` is the artifact's extension.
///
/// The alias holds nothing: a module's names are its own. Its handler is the
/// whole of what a link reaches, which is the shape the language settled on.
fn consumer_source(ext: &str) -> String {
    format!(
        r#"link "lib.{ext}" as m
assert m.items = null
assert m.n = null
assert m.greeting = null
emit Greet {{ who = "ada" }} to m get r
assert r.text = "hello ada"
"#
    )
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-lib-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

/// Writes `source` into `dir` and builds it for `target`, returning the
/// artifact.
fn build(dir: &Path, name: &str, source: &str, target: code::BuildTarget, out: &str) -> PathBuf {
    let path = dir.join(format!("{name}.code"));
    fs::write(&path, source).expect("write source");
    let artifact = dir.join(out);
    code::compile_file(&path, target, &artifact, false).unwrap_or_else(|e| {
        panic!("build {name} for {target:?}: {e}");
    });
    artifact
}

/// Compiles `dir/main.code` and runs it, returning the exit status. The
/// program asserts for itself, so success is the whole result.
fn run_compiled(dir: &Path, leak_check: bool) -> std::process::Output {
    let exe = dir.join("main");
    code::compile_file(&dir.join("main.code"), code::BuildTarget::Exe, &exe, false)
        .expect("compile the consumer");
    let mut cmd = Command::new(&exe);
    cmd.current_dir(dir);
    if leak_check {
        cmd.env("CODE_CHECK_LEAKS", "1");
    }
    cmd.output().expect("run the compiled consumer")
}

fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A `.so` built from `.code` is a module: its values arrive, its handlers
/// answer, and both output modes agree.
///
/// The leak check runs on the compiled half. A `.so` carries its own runtime,
/// so the module's permanent values are counted by *its* `live_blocks` and
/// never by the host's — the host's copies are the only thing the check here
/// can see, and they have to balance.
#[test]
fn a_shared_library_built_from_code_is_linkable_from_code() {
    let dir = temp_dir("shared");
    build(
        &dir,
        "lib",
        MODULE_SOURCE,
        code::BuildTarget::Shared,
        "lib.so",
    );
    fs::write(dir.join("main.code"), consumer_source("so")).expect("write consumer");

    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("main.code")
        .current_dir(&dir)
        .output()
        .expect("spawn code run");
    assert!(
        interpreted.status.success(),
        "code run rejected the .so module:\n{}",
        stderr_of(&interpreted)
    );

    let compiled = run_compiled(&dir, true);
    assert!(
        compiled.status.success(),
        "the compiled consumer rejected the .so module:\n{}",
        stderr_of(&compiled)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// The same module as a `.a`, linked into a compiled program.
///
/// No leak check, and the reason is the `.a` contract rather than anything
/// this build does: a static module shares the host's *one* runtime, and
/// `code_abi.h` says its exported values stay valid "for the module's whole
/// lifetime" — so the two heap blocks behind `items` and `joined` are still
/// held when the host's `main` ends, and `code_check_leaks` counts them. A C
/// module meets the same requirement with `static` storage and the same
/// visible result; `tests/native_modules/test_math_static` only avoids it by
/// exporting a single number. Documented in
/// `docs/todo/build-targets.md`.
#[test]
fn a_static_library_built_from_code_is_linkable_from_code() {
    let dir = temp_dir("static");
    build(
        &dir,
        "lib",
        MODULE_SOURCE,
        code::BuildTarget::Static,
        "lib.a",
    );
    fs::write(dir.join("main.code"), consumer_source("a")).expect("write consumer");

    let compiled = run_compiled(&dir, false);
    assert!(
        compiled.status.success(),
        "the compiled consumer rejected the .a module:\n{}",
        stderr_of(&compiled)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// An archive exports its three ABI entry points and nothing else.
///
/// This is the one property a consumer cannot demonstrate on its own, because
/// its failure is a *link* error in a program that has two of something. Both
/// sides of a static link generate the same internal names — `_code_init`,
/// `_code_dispatch_this`, `_code_slot_0_num` — so with those left global the
/// archive collides with its host, and two archives collide with each other.
/// It is also what `loader.rs` depends on when it reads the prefix back out:
/// exactly one symbol may end in `_code_module_dispatch`.
#[test]
fn an_archive_exports_only_its_abi_entry_points() {
    let dir = temp_dir("symbols");
    let archive = build(
        &dir,
        "lib",
        MODULE_SOURCE,
        code::BuildTarget::Static,
        "lib.a",
    );

    let listing = Command::new(NM)
        .args(["--defined-only", "-g"])
        .arg(&archive)
        .output()
        .expect("run nm");
    assert!(listing.status.success(), "nm failed on the archive");
    let mut exported: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .filter(|name| !name.ends_with(".o:"))
        // Windows' floating-point constants (`__real@3ff0000000000000`, the
        // bits of 1.0): global by name, but each one a COMDAT any copy of
        // which will do, so two archives holding the same never collide.
        .filter(|name| !(cfg!(windows) && name.starts_with("__real@")))
        // Mach-O spells each C name with an underscore in front.
        .map(|name| match name.strip_prefix('_') {
            Some(c_name) if cfg!(target_os = "macos") => c_name.to_owned(),
            _ => name.to_owned(),
        })
        .collect();
    exported.sort();

    assert_eq!(
        exported,
        vec![
            "lib_code_module_abi_version".to_string(),
            "lib_code_module_dispatch".to_string(),
        ],
        "an archive's global symbols are not just its ABI entry points — \
         anything else here collides with the host it is linked into"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A `.code` library omits `code_module_vars` entirely, which the ABI allows
/// ("a module that does not export it simply has no exported variables") —
/// and the alias then reads as an empty object rather than failing to link.
/// Every `.code` library is this shape now that a module exports no names;
/// a Rust native module still reports its own values through the same entry
/// point, which is untouched.
#[test]
fn a_code_library_has_no_vars_entry_point() {
    let dir = temp_dir("no-vars");
    let archive = build(
        &dir,
        "lib",
        "Ping { } =>\n    return Pong { ok = true }\n",
        code::BuildTarget::Static,
        "lib.a",
    );

    let listing = Command::new(NM)
        .args(["--defined-only", "-g"])
        .arg(&archive)
        .output()
        .expect("run nm");
    let text = String::from_utf8_lossy(&listing.stdout);
    assert!(
        !text.contains("code_module_vars"),
        "a `.code` library has no values to report, so it should not export \
         code_module_vars at all:\n{text}"
    );

    fs::write(
        dir.join("main.code"),
        "link \"lib.a\" as m\nassert m.anything = null\nemit Ping { } to m get r\nassert r.ok\n",
    )
    .expect("write consumer");
    let compiled = run_compiled(&dir, false);
    assert!(
        compiled.status.success(),
        "a handlers-only archive did not link:\n{}",
        stderr_of(&compiled)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A `.so` exports its ABI entry points and nothing of its own.
///
/// The `.a` half of this rule has been enforced since libraries shipped; the
/// `.so` half was not, and every `.code` library was handing out its whole
/// inside: `_code_init`, `_code_dispatch_this`, `_code_module_initialized`,
/// one symbol per top-level slot. A `.so` has its own symbol namespace, which
/// is why nothing had broken *yet* — but exporting a module's initialisation
/// guard and handler chain by name is an invitation for two libraries in one
/// process to answer for each other, and the names are generated identically
/// in every one of them.
///
/// The runtime functions (`code_release`, `code_native_open`, ...) stay
/// exported: they come from the C runtime linked in alongside, not from the
/// generated object, and a `.so` is required to carry its own copy.
#[test]
fn a_shared_library_exports_only_its_abi_entry_points() {
    let dir = temp_dir("so_symbols");
    let library = build(
        &dir,
        "lib",
        MODULE_SOURCE,
        code::BuildTarget::Shared,
        "lib.so",
    );

    // Mach-O has no separate dynamic symbol table: its exported symbols are
    // the external ones, each C name with an underscore in front. A Windows
    // DLL's exports are its export table, which `llvm-readobj --coff-exports`
    // lists one `Name: name` to an entry; listed the same way here.
    let mac = cfg!(target_os = "macos");
    let listing = if cfg!(windows) {
        let table = Command::new("llvm-readobj")
            .arg("--coff-exports")
            .arg(&library)
            .output()
            .expect("run llvm-readobj");
        assert!(table.status.success(), "llvm-readobj failed on the library");
        let names: String = String::from_utf8_lossy(&table.stdout)
            .lines()
            .filter_map(|line| line.trim().strip_prefix("Name: "))
            .map(|name| format!("T {}\n", name.trim()))
            .collect();
        std::process::Output {
            stdout: names.into_bytes(),
            ..table
        }
    } else {
        Command::new("nm")
            .args(["--defined-only", if mac { "-g" } else { "-D" }])
            .arg(&library)
            .output()
            .expect("run nm")
    };
    assert!(listing.status.success(), "nm failed on the library");
    let leaked: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .map(|name| match name.strip_prefix('_') {
            Some(c_name) if mac => c_name,
            _ => name,
        })
        .filter(|name| name.starts_with("_code_"))
        .map(str::to_owned)
        .collect();

    assert!(
        leaked.is_empty(),
        "a .so should keep its internals to itself, but exports: {leaked:?}"
    );

    let listing = String::from_utf8_lossy(&listing.stdout);
    for entry in ["code_module_abi_version", "code_module_dispatch"] {
        assert!(
            listing.contains(entry),
            "a .so must still export '{entry}':\n{listing}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Two `.code` libraries in one program each answer for themselves.
///
/// Both are generated by the same compiler from the same shapes, so every
/// internal name in one is also in the other. This is the property that
/// depends on the test above, and the reason it is worth having: a program
/// that hosts more than one application is exactly a program with two of
/// these loaded at once.
#[test]
fn two_shared_libraries_do_not_answer_for_each_other() {
    let dir = temp_dir("two_libs");
    build(
        &dir,
        "one",
        "who = \"one\"\n\nName { } =>\n    return Named { who = who }\n",
        code::BuildTarget::Shared,
        "one.so",
    );
    build(
        &dir,
        "two",
        "who = \"two\"\n\nName { } =>\n    return Named { who = who }\n",
        code::BuildTarget::Shared,
        "two.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"link "one.so" as a
link "two.so" as b


emit Name { } to a get first
emit Name { } to b get second
assert first.who = "one"
assert second.who = "two"
"#,
    )
    .expect("write consumer");

    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("main.code")
        .current_dir(&dir)
        .output()
        .expect("spawn code run");
    assert!(
        interpreted.status.success(),
        "interpreted: two libraries answered for each other:\n{}",
        stderr_of(&interpreted)
    );

    let compiled = run_compiled(&dir, true);
    assert!(
        compiled.status.success(),
        "compiled: two libraries answered for each other:\n{}",
        stderr_of(&compiled)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A `.so` whose top level fails does not end whoever linked it (ticket 181
/// in my-euglena-apps: one held application's failed `assert` took the whole
/// host down). The failure is still said on stderr; then every particle sent
/// to the module is answered with it as an Exception, and the linker carries
/// on — in both output modes, and with the linker's own blocks balanced.
#[test]
fn a_shared_library_whose_top_level_fails_answers_with_the_failure() {
    let dir = temp_dir("failed_start");
    build(
        &dir,
        "bad",
        "Hello { } =>\n    return Hi\n\nassert false\n",
        code::BuildTarget::Shared,
        "bad.so",
    );
    fs::write(
        dir.join("main.code"),
        r#"link "bad.so" as m
emit Hello { } to m get first
assert first is Exception
assert first.source = "core"
assert first.message[0, 15) = "did not start: "
emit Hello { } to m get again
assert again is Exception
assert again.message = first.message
"#,
    )
    .expect("write consumer");

    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("run")
        .arg("main.code")
        .current_dir(&dir)
        .output()
        .expect("spawn code run");
    assert!(
        interpreted.status.success(),
        "interpreted: the module's failure ended the linker:\n{}",
        stderr_of(&interpreted)
    );
    assert!(
        stderr_of(&interpreted).contains("assertion failed"),
        "the failure should still be said:\n{}",
        stderr_of(&interpreted)
    );

    let compiled = run_compiled(&dir, true);
    assert!(
        compiled.status.success(),
        "compiled: the module's failure ended the linker:\n{}",
        stderr_of(&compiled)
    );

    let _ = fs::remove_dir_all(&dir);
}
