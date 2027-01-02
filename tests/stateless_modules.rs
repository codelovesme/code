// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A module that keeps no state is loaded once, however often it is linked
//! (`code_abi.h` item 12); one that does not say so gets
//! its own copy for every `link new`.
//!
//! Counted from the outside: the program asks a shell how many in-memory
//! module images its own process holds. A link and a `link new` of `process`, which makes
//! no such declaration, are two images; the same two of `strings`, which does,
//! are none — it is the file itself, opened once.
#![cfg(feature = "llvm")]
#[path = "support/modules.rs"]
mod modules;
use std::{fs, process::Command};

const PROGRAM: &str = r#"
link "native_modules/strings.so" as a
link new "native_modules/strings.so" as b
link "native_modules/process.so" as p1
link new "native_modules/process.so" as p2

send Length { value = "abc" } to a get x
assert x.value = 3
send Length { value = "ab" } to b get y
assert y.value = 2

send Run { command = "sh", args = ["-c", "ls -l /proc/\$PPID/fd | grep -c memfd:code-module"] } to p1 get r
assert r.success
send Trim { value = r.stdout } to b get images
assert images.value = "2"
"#;

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "counts the memfd images a process holds, through /proc"
)]
fn a_stateless_module_is_one_instance_and_others_one_per_link() {
    let dir = std::env::temp_dir().join(format!("code-stateless-{}", std::process::id()));
    fs::create_dir_all(dir.join("native_modules")).unwrap();
    for name in ["strings", "process"] {
        modules::place(
            modules::build_so(name),
            dir.join(format!("native_modules/{name}.so")),
        )
        .unwrap();
    }
    let source = dir.join("program.code");
    fs::write(&source, PROGRAM).unwrap();

    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", "--interpret"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        interpreted.status.success(),
        "interpreted: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );

    for release in [false, true] {
        let bin = dir.join(if release { "release" } else { "dev" });
        code::compile_file(&source, code::BuildTarget::Exe, &bin, release).unwrap();
        let out = Command::new(&bin).output().unwrap();
        assert!(
            out.status.success(),
            "compiled (release {release}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// A module with state, opened once and instantiated per link (`code_abi.h`
/// item 13): two links of `jwt` are no images of their own, and
/// their settings still stay apart — the second `Config` must not change
/// what the first signs with (`link_names_one_module.code`'s case).
const INSTANCES: &str = r#"
link "native_modules/jwt.so" as first
link new "native_modules/jwt.so" as second
link "native_modules/process.so" as p
link "native_modules/strings.so" as s

send Config { secret = "first-secret" } to first get a
assert a.ok
send Config { secret = "second-secret" } to second get b
assert b.ok

send Sign { sub = "someone" } to first get one
send Sign { sub = "someone" } to second get two
assert not one.token = two.token
send Decode { token = one.token } to first get mine
assert mine.valid
send Decode { token = two.token } to first get theirs
assert not theirs.valid
send Decode { token = two.token } to second get hers
assert hers.valid

send Run { command = "sh", args = ["-c", "ls -l /proc/\$PPID/fd | grep -c memfd:code-module"] } to p get r
send Trim { value = r.stdout } to s get images
assert images.value = "1"
"#;

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "counts the memfd images a process holds, through /proc"
)]
fn a_module_with_instances_is_one_image_with_settings_per_link() {
    let dir = std::env::temp_dir().join(format!("code-instances-{}", std::process::id()));
    fs::create_dir_all(dir.join("native_modules")).unwrap();
    for name in ["jwt", "process", "strings"] {
        modules::place(
            modules::build_so(name),
            dir.join(format!("native_modules/{name}.so")),
        )
        .unwrap();
    }
    let source = dir.join("program.code");
    fs::write(&source, INSTANCES).unwrap();

    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", "--interpret"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        interpreted.status.success(),
        "interpreted: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    for release in [false, true] {
        let bin = dir.join(if release { "release" } else { "dev" });
        code::compile_file(&source, code::BuildTarget::Exe, &bin, release).unwrap();
        let out = Command::new(&bin).output().unwrap();
        assert!(
            out.status.success(),
            "compiled (release {release}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// A module that answers later from a thread of its own, opened once with an
/// instance — and a queue — per link (`code_abi.h` item 13):
/// both links' `later` answers arrive, each carrying the id its own `Get`
/// was given, and no copy of the module's file is held.
const QUEUES: &str = r#"
link "native_modules/http_client.so" as one
link new "native_modules/http_client.so" as two
link "native_modules/arrays.so" as arrays
link "native_modules/process.so" as p
link "native_modules/strings.so" as s

arrived = []
HttpResponse { ok ∈ Boolean, _request_id ∈ Number as id, … } =>
    arrived += [id]
    return Seen {}

send Get { url = "http://127.0.0.1:1/", later = true } to one get first
send Get { url = "http://127.0.0.1:1/", later = true } to two get second
spins = 0
loop
    spins += 1
    send Length { value = arrived } to arrays get n
    if n.value = 2
        break
    if spins > 4000000
        break
send Length { value = arrived } to arrays get n
assert n.value = 2
send Contains { value = arrived, item = first.value } to arrays get has_first
assert has_first.value
send Contains { value = arrived, item = second.value } to arrays get has_second
assert has_second.value

send Run { command = "sh", args = ["-c", "ls -l /proc/\$PPID/fd | grep -c memfd:code-module"] } to p get r
send Trim { value = r.stdout } to s get images
assert images.value = "1"
"#;

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "counts the memfd images a process holds, through /proc"
)]
fn a_module_that_answers_later_has_a_queue_per_link() {
    let dir = std::env::temp_dir().join(format!("code-instance-queues-{}", std::process::id()));
    fs::create_dir_all(dir.join("native_modules")).unwrap();
    for name in ["http_client", "arrays", "process", "strings"] {
        modules::place(
            modules::build_so(name),
            dir.join(format!("native_modules/{name}.so")),
        )
        .unwrap();
    }
    let source = dir.join("program.code");
    fs::write(&source, QUEUES).unwrap();
    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", "--interpret"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        interpreted.status.success(),
        "interpreted: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    for release in [false, true] {
        let bin = dir.join(if release { "release" } else { "dev" });
        code::compile_file(&source, code::BuildTarget::Exe, &bin, release).unwrap();
        let out = Command::new(&bin).output().unwrap();
        assert!(
            out.status.success(),
            "compiled (release {release}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
