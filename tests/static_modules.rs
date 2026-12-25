// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Real first-party modules linked into one program (ticket 141).
//!
//! Each archive is built the way a release builds it,
//! `scripts/build-module-static.sh`: a `staticlib` with no runtime of its
//! own, its exports renamed `<module>_code_module_*` and everything else
//! kept private, so several Rust modules — each with its own copy of the
//! standard library — link into one executable without a clash.
//!
//! Covered here: two archives side by side (math, strings); a module with
//! state linked under two names keeping both settings (jwt, through an
//! instance per alias — `code_abi.h` item 13); a module that pushes from a
//! thread of its own and holds the program open until it has (timer); and
//! a module that starts a child process (process, whose spawn symbol glibc
//! before 2.42 spells only `_np`); and the refusal of a module with state but
//! no instances under a second name (process again). The executables need no `.so` beside them: the modules are in
//! them.
#![cfg(feature = "llvm")]
#[path = "support/modules.rs"]
mod modules;
use std::{fs, path::Path, process::Command};

fn archive(name: &str, dir: &Path) {
    let status = modules::script("build-module-static.sh")
        .arg(name)
        .arg(dir)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "building {name}.a: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let platform = code::module_install::current_platform();
    let built = dir.join(format!("{name}-{platform}.a"));
    fs::rename(&built, dir.join(format!("{name}.a"))).unwrap();
    fs::rename(
        dir.join(format!("{name}-{platform}.a.libs")),
        dir.join(format!("{name}.a.libs")),
    )
    .unwrap();
}

const PROGRAM: &str = r#"
link "math.a" as math
link "strings.a" as text
link "strings.a" as again
link "jwt.a" as first
link "jwt.a" as second
link "timer.a" as clock
link "console.a" as term
link "http_client.a" as web
link "http_client.a" as web2
link "arrays.a" as arrays
link "process.a" as shell

emit Floor { value = 3.7 } to math get f
assert f.value = 3
emit Upper { value = "abc" } to text get u
assert u.value = "ABC"
emit Length { value = "héllo" } to again get n
assert n.value = 5

emit Config { secret = "first-secret" } to first get a
assert a.ok
emit Config { secret = "second-secret" } to second get b
assert b.ok
emit Sign { sub = "someone" } to first get one
emit Sign { sub = "someone" } to second get two
assert not one.token = two.token
emit Decode { token = one.token } to first get mine
assert mine.valid
emit Decode { token = two.token } to first get theirs
assert not theirs.valid
emit Decode { token = two.token } to second get hers
assert hers.valid
emit Sign { } to first get bad
assert bad is Exception
emit Nothing { } to first get unknown
assert unknown = null

| Two linked-in aliases of a module that answers later from its own
| thread, each instance with its own queue (ticket 178).
arrived = []
HttpResponse { ok, _request_id as id, … } =>
    arrived += [id]
    return Seen {}
emit Get { url = "http://127.0.0.1:1/", later = true } to web get one_sent
emit Get { url = "http://127.0.0.1:1/", later = true } to web2 get two_sent
spins = 0
loop
    spins += 1
    emit Length { value = arrived } to arrays get waiting
    if waiting.value = 2
        break
    if spins > 4000000
        break
emit Length { value = arrived } to arrays get landed
assert landed.value = 2

| A module that starts a child process, beside modules that never do. Their
| copies of the standard library leave its spawn symbols behind as strong
| undefined names, and glibc before 2.42 has only the `_np` spelling of one.
emit Run { command = "/bin/sh", args = ["-c", "exit 0"] } to shell get ran
assert ran.success

Refresh { what } =>
    emit Print { value = "fired $what" } to term
emit Delay { ms = 20, then = { _class = "Refresh", what = "prices" } } to clock get d
emit Print { value = "waiting" } to term
"#;

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "native module archives are built on Linux only (scripts/build-module-static.sh)"
)]
fn real_modules_link_into_one_program() {
    let dir = std::env::temp_dir().join(format!("code-static-modules-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for name in [
        "math",
        "strings",
        "jwt",
        "timer",
        "console",
        "process",
        "http_client",
        "arrays",
    ] {
        archive(name, &dir);
    }
    let source = dir.join("program.code");
    fs::write(&source, PROGRAM).unwrap();
    for release in [false, true] {
        let bin = dir.join(if release { "release" } else { "dev" });
        code::compile_file(&source, code::BuildTarget::Exe, &bin, release)
            .unwrap_or_else(|e| panic!("build (release {release}): {e}"));
        let out = Command::new(&bin).output().unwrap();
        assert!(
            out.status.success(),
            "run (release {release}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "waiting\nfired prices\n",
            "the timer's push arrives before the program ends"
        );
    }
    // What made that run possible: no module `.so` anywhere the program
    // could have opened one.
    let shared: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "so"))
        .collect();
    assert!(shared.is_empty(), "no .so beside the program: {shared:?}");

    let twice = dir.join("twice.code");
    fs::write(
        &twice,
        "link \"process.a\" as p1\nlink \"process.a\" as p2\n",
    )
    .unwrap();
    let refused = code::compile_file(&twice, code::BuildTarget::Exe, &dir.join("twice"), false)
        .expect_err("a module with state and no instances, linked in under two names");
    assert!(
        refused.contains("already linked under another name"),
        "{refused}"
    );
}

/// `code_abi.h` item 14 in the layout applications use: `interpreter.a`
/// linked into the program, so its base is the program's own dispatch
/// chain through the one runtime. A loaded program emits to `arrays` by
/// name and the program's `Offer`/`Module` handlers answer it.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "native module archives are built on Linux only (scripts/build-module-static.sh)"
)]
fn a_static_plasmid_reaches_its_base() {
    let dir = std::env::temp_dir().join(format!("code-static-plasmid-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for name in ["interpreter", "arrays", "console"] {
        archive(name, &dir);
    }
    let source = dir.join("program.code");
    fs::write(
        &source,
        r#"link "interpreter.a" as plasmid
link "arrays.a" as arrays
link "console.a" as term

Offer { app, name } =>
    if name = "arrays", return Offered
    return Refused

Module { app, name, particle } =>
    emit particle to arrays get answer
    return answer

rule = "Measure { items } =>\n    emit Length { value = items } to arrays get size\n    return Measured { size = size.value }\n"
emit Load { source = rule, name = "measurer", host = true } to plasmid get loaded
assert loaded is Loaded
emit Send { id = loaded.id, particle = Measure { items = [1, 2, 3] } } to plasmid get measured
assert measured.size = 3
emit Load { source = "emit Nope {} to secrets get _\n", host = true } to plasmid get refused
assert refused is Exception
size = measured.size
emit Print { value = "measured $size" } to term
"#,
    )
    .unwrap();
    let bin = dir.join("plasmid");
    code::compile_file(&source, code::BuildTarget::Exe, &bin, false)
        .unwrap_or_else(|e| panic!("build: {e}"));
    let out = Command::new(&bin).output().unwrap();
    assert!(
        out.status.success(),
        "run: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "measured 3\n");
}

/// `code_abi.h` item 15 in an archive: `http_server.a` pushes each request
/// under a number and hears the answer through a direct call that carries
/// it, so the late answer to `/slow` does not reach the next caller.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "native module archives are built on Linux only (scripts/build-module-static.sh)"
)]
fn a_static_server_answers_the_caller_that_asked() {
    let dir = std::env::temp_dir().join(format!("code-static-server-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    archive("http_server", &dir);
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let source = dir.join("program.code");
    fs::write(
        &source,
        r#"link "http_server.a" as srv

Request { path, … } =>
    if path = "/slow"
        emit Timestamp to core get start
        loop
            emit Timestamp to core get now
            if now.value - start.value ≥ 4
                break
    return Response { body = "for $path" }

emit Config { port = PORT, response_timeout_seconds = 2.5 } to srv
emit Listen {} to srv
"#
        .replace("PORT", &port.to_string()),
    )
    .unwrap();
    let bin = dir.join("server");
    code::compile_file(&source, code::BuildTarget::Exe, &bin, false)
        .unwrap_or_else(|e| panic!("build: {e}"));
    let mut child = Command::new(&bin).spawn().unwrap();
    let ask = |path: &str| {
        use std::io::{Read, Write};
        for _ in 0..100 {
            if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
                let mut answer = String::new();
                write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
                stream.read_to_string(&mut answer).unwrap();
                return answer;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        String::new()
    };
    let answers = ["/slow", "/one", "/two"].map(ask);
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
    assert!(answers[0].starts_with("HTTP/1.1 504"), "{}", answers[0]);
    assert!(answers[1].ends_with("for /one"), "{}", answers[1]);
    assert!(answers[2].ends_with("for /two"), "{}", answers[2]);
}
