// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Real native binaries must produce the interpreter's existing trace contract.
use std::{fs, process::Command};

fn cli(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .current_dir(dir)
        .env("CODE_CHECK_LEAKS", "1")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn compiled_boundaries_match_and_replay() {
    let dir = std::env::temp_dir().join(format!("compiled-trace-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("child.code"),
        "link \"main.code\" as main\nChild {} =>\n    send Parent to main get p\n    return p\n",
    )
    .unwrap();
    fs::write(dir.join("main.code"), "link \"child.code\" as child\nParent {} =>\n    send Linked to core get n\n    return Answer { value = n.value }\nOuter {} =>\n    send Child to child get c\n    send Missing to this get missing\n    assert missing ∈ Exception\n    return c\nBroken {} =>\n    x = 1 / 0\n    return x\nsend Outer to this\nsend Broken to this get broken\nassert broken ∈ Exception\nsend Unknown to core get unknown\nassert unknown ∈ Exception\n").unwrap();
    let interpreted = cli(&dir, &["trace"]);
    assert!(
        interpreted.status.success(),
        "{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    let compiled = cli(&dir, &["trace", "--compiled"]);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&interpreted.stdout)
    );
    let trace = code::trace::parse_trace(std::str::from_utf8(&compiled.stdout).unwrap()).unwrap();
    assert_eq!(
        trace
            .events
            .iter()
            .map(|e| (e.sequence, e.depth, e.target.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (0, 0, "this"),
            (1, 1, "file:child"),
            (2, 2, "file:main"),
            (3, 3, "core"),
            (4, 1, "this"),
            (5, 0, "this"),
            (6, 0, "core")
        ]
    );
    assert_eq!(compiled.stdout, cli(&dir, &["trace", "--compiled"]).stdout);
    assert!(cli(&dir, &["trace", "--compiled", "-o", "trace.json"])
        .status
        .success());
    assert!(cli(&dir, &["replay", "trace.json"]).status.success());
    // Unchecked: `Missing` has no handler, which is part of what is traced.
    assert!(
        cli(&dir, &["build", "--no-check", "main.code", "-o", "plain"])
            .status
            .success()
    );
    let plain = Command::new(dir.join("plain"))
        .env("CODE_TRACE_FILE", dir.join("off.json"))
        .output()
        .unwrap();
    assert!(plain.status.success());
    assert!(plain.stdout.is_empty());
    assert!(!dir.join("off.json").exists());
    fs::remove_dir_all(dir).unwrap();
}

/// An `emit` is recorded once for each who heard it, named as the main file
/// names them, and one that nobody hears is not there.
#[test]
fn events_are_recorded_and_replay() {
    let dir = std::env::temp_dir().join(format!("compiled-trace-emit-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("far.code"),
        "Ordered { n ∈ Number } =>\n    return Far\n",
    )
    .unwrap();
    fs::write(
        dir.join("other.code"),
        "link \"far.code\" as far\nOrdered { n ∈ Number } =>\n    return Other\n\
         Alone =>\n    emit Told to base\n    return Done\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.code"),
        "link \"other.code\" as other\nOrdered { n ∈ Number } =>\n    send Inner to this\n    \
         emit Alone\n    return Main\nInner =>\n    return Done\nTold =>\n    return Done\n\
         \
         emit Ordered { n = 1 }\nemit Nobody\nemit Alone to other\n\
         emit Linked to core\n",
    )
    .unwrap();
    let interpreted = cli(&dir, &["trace"]);
    let compiled = cli(&dir, &["trace", "--compiled"]);
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&interpreted.stdout),
        "{}{}",
        String::from_utf8_lossy(&compiled.stderr),
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert!(
        interpreted.status.success(),
        "{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    let trace = code::trace::parse_trace(std::str::from_utf8(&compiled.stdout).unwrap()).unwrap();
    let events = trace.events.iter();
    let events: Vec<_> = events
        .map(|e| (e.depth, e.target.as_str(), e.particle_class.as_str()))
        .collect();
    assert_eq!(
        events,
        vec![
            (0, "file", "Ordered"),
            (0, "file:other", "Ordered"),
            (0, "this", "Ordered"),
            (1, "this", "Inner"),
            (0, "file:other", "Alone"),
            (0, "core", "Linked"),
            (0, "file:other", "Alone"),
            (0, "this", "Told"),
            (0, "this", "Told"),
        ]
    );
    fs::write(dir.join("trace.json"), &compiled.stdout).unwrap();
    let replayed = cli(&dir, &["replay", "trace.json"]);
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stdout)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn compiled_trace_errors_do_not_publish_a_successful_trace() {
    let dir = std::env::temp_dir().join(format!("compiled-trace-error-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for source in [
        "send 5 to this\n",
        "x = 1 / 0\n",
        "gone = RemovedLength\nsend gone to core\nx = 1 / 0\n",
    ] {
        fs::write(dir.join("main.code"), source).unwrap();
        for args in [vec!["trace"], vec!["trace", "--compiled"]] {
            let out = cli(&dir, &args);
            assert!(!out.status.success());
            assert!(out.stdout.is_empty());
            assert!(String::from_utf8_lossy(&out.stderr).contains("error:"));
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn native_aliases_failed_dispatch_and_snapshots_match() {
    let dir = std::env::temp_dir().join(format!("compiled-trace-native-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    // A real native module, returning the borrowed input without changing it.
    fs::write(
        dir.join("echo.c"),
        r#"
#include "code_abi.h"
#include <string.h>
void code_release(CodeValue *value) { (void)value; }
unsigned int code_module_abi_version(void) { return CODE_ABI_VERSION; }
void code_module_dispatch(CodeValue *out, const CodeValue *particle) {
    *out = *particle;
    for (long long i = 0; i < code_list_len(particle); i++) {
        if (!strcmp(code_list_keys(particle)[i], "reply"))
            *out = *(CodeValue *)((char *)code_list_items(particle) + i * CODE_VALUE_SLOT_SIZE);
    }
    out->heap = 0;
}
"#,
    )
    .unwrap();
    // Windows: clang for Visual C++, as `code build` compiles there, its
    // DLL exporting the module's three entry points by name.
    let mut cc = Command::new(if cfg!(windows) { "clang" } else { "cc" });
    if cfg!(windows) {
        cc.args([
            "-shared",
            "-Wl,/EXPORT:code_release,/EXPORT:code_module_abi_version,/EXPORT:code_module_dispatch",
        ]);
    } else {
        cc.args(["-shared", "-fPIC"]);
    }
    let built = cc
        .arg("-I")
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .arg(dir.join("echo.c"))
        .arg("-o")
        .arg(dir.join("echo.so"))
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    fs::write(
        dir.join("main.code"),
        r#"link "echo.so" as echo
bad = { _module = 999 }
Fail {} =>
    send Missing to bad
    return Unreachable
Again {} =>
    p = Again
    send p to this get r
    return r
Nested {} =>
    gone = RemovedLength
    send gone to core get removed
    assert removed ∈ Exception
    send Packet { values = [1.25, -0.0, true, false, null, "é\n\t\"\\"] } to echo get a
    return a
send Fail to this get failed
assert failed ∈ Exception
send Again to this get again
assert again ∈ Exception
i = 0
loop
    if i = 50, break
    send Nested to this
    i = i + 1
send Packet { reply = "quoted\" line\n" } to echo
send Packet { reply = [1, true, null] } to echo
send Packet { reply = 42.5 } to echo
send Packet { reply = false } to echo
send Packet { reply = null } to echo get nothing
assert nothing ∈ Exception
send { _class = 4 } to core get odd
assert odd ∈ Exception
"#,
    )
    .unwrap();
    let interpreted = cli(&dir, &["trace"]);
    let compiled = cli(&dir, &["trace", "--compiled"]);
    assert!(
        interpreted.status.success(),
        "{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&interpreted.stdout)
    );
    let trace = code::trace::parse_trace(std::str::from_utf8(&compiled.stdout).unwrap()).unwrap();
    assert_eq!(trace.events[1].target, "module:bad");
    assert_eq!(trace.events[1].answer, code::value::Value::Null);
    // `Again` re-enters itself through a variable until the depth bound
    // refuses it: the deepest boundary sits at the bound, and the first
    // `Nested` after it is back at the top level.
    let deepest = trace.events.iter().map(|e| e.depth).max().unwrap();
    assert_eq!(deepest, code::interpreter::MOST_LIVE);
    let first_nested = trace
        .events
        .iter()
        .find(|e| e.particle_class == "Nested")
        .expect("Nested is traced");
    assert_eq!(first_nested.depth, 0);
    assert_eq!(trace.events.last().unwrap().particle_class, "");
    fs::remove_dir_all(dir).unwrap();
}
