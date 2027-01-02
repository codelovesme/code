// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The `net_server` / `net_client` pair, driven by each other.
//!
//! A `.code` fixture cannot test this: it takes two programs, one still
//! running while the other sends to it. The no-network halves — every way
//! `Send` refuses, the whole `Config`/`Listen`/`Stop` lifecycle — live in
//! `tests/net_client_diagnostics.code` and `tests/net_server_lifecycle.code`
//! instead, where they cost nothing. What is here is the part that needs two
//! processes: a particle crossing the wire and an answer coming back.
//!
//! Both output modes, because a module is exactly where `code run` and
//! `code build` could differ.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

#[path = "support/cpu.rs"]
mod cpu;
#[path = "support/modules.rs"]
mod modules;
#[path = "support/ports.rs"]
mod ports;
use ports::free_port;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

/// Build one module and return its `.so`.
fn build_module(name: &str) -> PathBuf {
    modules::build_so(name)
}

/// A directory with both modules in it, ready for `link "<name>.so"`.
fn workspace(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-net-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    // Beside the programs: `link` resolves against the linking file's own
    // directory first, so this needs no install and no search path.
    modules::place(build_module("net_server"), dir.join("net_server.so"))
        .expect("copy net_server.so");
    modules::place(build_module("net_client"), dir.join("net_client.so"))
        .expect("copy net_client.so");
    dir
}

/// Start `source` under `mode` (`"run"` interprets, `"build"` compiles first).
fn start(dir: &Path, mode: &str, source: &Path, exe_name: &str) -> Child {
    if mode == "run" {
        Command::new(env!("CARGO_BIN_EXE_code"))
            .arg("run")
            .arg(source)
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn code run")
    } else {
        let exe = dir.join(exe_name);
        code::compile_file(source, code::BuildTarget::Exe, &exe, false).expect("compile");
        Command::new(&exe)
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the compiled program")
    }
}

/// Run `source` to completion under `mode` and return whether it succeeded.
/// The client programs assert on what came back, so their exit status *is*
/// the assertion.
fn run_to_end(dir: &Path, mode: &str, source: &Path, exe_name: &str) -> bool {
    let mut child = start(dir, mode, source, exe_name);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait().expect("poll the client") {
            Some(status) => return status.success(),
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{mode}: the client never finished");
            }
        }
    }
}

/// Wait until something is listening on `port`, so a client never races the
/// server's `Listen`. A server that ended instead is said so: its own words
/// are on stderr, just above.
fn await_listening(port: u16, server: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        // A connection to a port nobody listens on can meet itself, where the
        // system takes its own side's port from the same range: both ends are
        // then one address, and no server is there.
        if let Ok(probe) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            if probe.local_addr().ok() != probe.peer_addr().ok() {
                return;
            }
        }
        if let Some(status) = server.try_wait().expect("poll the server") {
            panic!("the server for port {port} ended before it listened: {status}");
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("nothing came up on port {port}");
}

/// A particle crosses the wire, a chain of handlers answers it, and the answer
/// comes back — with `_class` intact at every hop.
///
/// The chain is the point. `net_server` opens no envelope: it hands the
/// particle to the program, and the program does authentication in one
/// handler, authorization in the next, and only then emits the *inner*
/// particle — which is held in a variable, so which handler runs is decided
/// by its class at runtime. That is the whole reason these modules carry no
/// policy of their own.
#[test]
fn a_particle_crosses_the_wire_and_a_handler_chain_answers_it() {
    let dir = workspace("round-trip");

    for mode in ["run", "build"] {
        let port = free_port();

        let server = dir.join(format!("server-{mode}.code"));
        fs::write(
            &server,
            format!(
                r#"link "net_server.so" as net

Ping {{ value ∈ Number, app ∈ String ∪ Null }} =>
    return Pong {{ value = value + 1 }}
Destination {{ app ∈ String ∪ Null }} =>
    return Arrived {{ app = app }}

Authenticated {{ user ∈ String, particle ∈ Particle }} =>
    send particle to this get inner
    return Answered {{ user = user, inner = inner }}

Impulse {{ token ∈ String, app ∈ String ∪ Null, particle ∈ Particle, … }} =>
    if token = ""
        return Denied {{ reason = "no token" }}
    send Authenticated {{ user = "u-" + token, particle = particle }} to this get r
    return r

send Config {{ port = {port} }} to net get c
assert c.ok
send Listen {{ }} to net get l
assert l.ok
"#
            ),
        )
        .expect("write the server");

        let mut child = start(&dir, mode, &server, &format!("server-{mode}"));
        await_listening(port, &mut child);

        // The good path: the token survives, the app segment arrives, the
        // inner particle is dispatched by its own class, and the nested answer
        // comes back whole.
        let client = dir.join(format!("client-{mode}.code"));
        fs::write(
            &client,
            format!(
                r#"link "net_client.so" as net

send Config {{ url = "http://127.0.0.1:{port}/demo" }} to net get configured
assert configured.ok
send Send {{
    particle = Impulse {{ token = "t1", particle = Ping {{ value = 41 }} }}
}} to net get answer

assert answer ∈ Answered
assert answer.user = "u-t1"
assert answer.inner ∈ Pong
assert answer.inner.value = 42

link new "net_client.so" as other
send Config {{ url = "http://127.0.0.1:{port}/other" }} to other get other_config
assert other_config.ok
send Send {{ particle = Destination {{}} }} to net get original
assert original.app = "demo"
send Send {{ particle = Destination {{}} }} to other get separate
assert separate.app = "other"
send Config {{ url = "http://127.0.0.1:{port}/changed" }} to other get changed
assert changed.ok
send Send {{ particle = Destination {{}} }} to net get still_original
assert still_original.app = "demo"
"#
            ),
        )
        .expect("write the client");
        assert!(
            run_to_end(&dir, mode, &client, &format!("client-{mode}")),
            "{mode}: the round trip did not answer as expected; the server ended: {:?}",
            child.try_wait()
        );

        // The refused path: the same chain, stopping at the first handler.
        // Proof the program's own policy is what decides, not the module.
        let denied = dir.join(format!("denied-{mode}.code"));
        fs::write(
            &denied,
            format!(
                r#"link "net_client.so" as net

send Config {{ url = "http://127.0.0.1:{port}/demo" }} to net get configured
assert configured.ok
send Send {{
    particle = Impulse {{ token = "", particle = Ping {{ value = 1 }} }}
}} to net get answer

assert answer ∈ Denied
assert answer.reason = "no token"
"#
            ),
        )
        .expect("write the denied client");
        assert!(
            run_to_end(&dir, mode, &denied, &format!("denied-{mode}")),
            "{mode}: an empty token should have been denied by the program"
        );

        // A class nothing handles is answered at once rather than left to time
        // out: the sender finds out that nobody took it.
        let unhandled = dir.join(format!("unhandled-{mode}.code"));
        fs::write(
            &unhandled,
            format!(
                r#"link "net_client.so" as net

send Config {{ url = "http://127.0.0.1:{port}/demo" }} to net get configured
assert configured.ok
send Send {{
    particle = Whatever {{ }}
}} to net get answer

assert answer ∈ Exception
"#
            ),
        )
        .expect("write the unhandled client");
        assert!(
            run_to_end(&dir, mode, &unhandled, &format!("unhandled-{mode}")),
            "{mode}: an unhandled class should be told to its sender"
        );

        let _ = child.kill();
        let _ = child.wait();
    }

    let _ = fs::remove_dir_all(&dir);
}

/// The server writes no keep-alive loop, costs nothing while idle, and ends
/// when a sender asks it to.
///
/// All three are the same mechanism: `net_server` reports itself serving while
/// its accept thread lives, the host keeps the program up for exactly that
/// long and parks rather than spinning, and `Stop` — sent from a handler, so
/// over the wire — ends the thread and lets `main` finish.
#[test]
fn the_server_idles_at_nothing_and_stop_ends_it_over_the_wire() {
    let dir = workspace("lifecycle");

    for mode in ["run", "build"] {
        let port = free_port();

        let server = dir.join(format!("server-{mode}.code"));
        fs::write(
            &server,
            format!(
                r#"link "net_server.so" as net

Ping {{ app ∈ String ∪ Null }} =>
    return Pong {{ }}

Quit {{ app ∈ String ∪ Null }} =>
    send Stop {{ }} to net get s
    assert s.ok
    return Bye {{ }}

send Config {{ port = {port} }} to net get c
assert c.ok
send Listen {{ }} to net get l
assert l.ok
"#
            ),
        )
        .expect("write the server");

        let mut child = start(&dir, mode, &server, &format!("server-{mode}"));
        await_listening(port, &mut child);
        let pid = child.id();

        // Idle at nothing. Asserted as a fraction of wall time with a wide
        // margin: the host parks on its own queue, so this is about 1% of a
        // core, and anything under a quarter is unambiguous on a busy machine.
        let window = Duration::from_secs(2);
        let before = cpu::cpu_seconds(pid);
        thread::sleep(window);
        let used = cpu::cpu_seconds(pid) - before;
        assert!(
            used < window.as_secs_f64() * 0.25,
            "{mode}: an idle server burned {used:.2}s of CPU over {:.0}s of doing nothing",
            window.as_secs_f64()
        );

        // Still serving after being left alone, so the host went back to
        // waiting rather than falling out of it.
        let ping = dir.join(format!("ping-{mode}.code"));
        fs::write(
            &ping,
            format!(
                r#"link "net_client.so" as net
send Config {{ url = "http://127.0.0.1:{port}" }} to net get configured
assert configured.ok
send Send {{ particle = Ping {{ }} }} to net get r
assert r ∈ Pong
"#
            ),
        )
        .expect("write the ping client");
        assert!(
            run_to_end(&dir, mode, &ping, &format!("ping-{mode}")),
            "{mode}: still-serving check failed"
        );

        // And a sender can ask it to shut down.
        let quit = dir.join(format!("quit-{mode}.code"));
        fs::write(
            &quit,
            format!(
                r#"link "net_client.so" as net
send Config {{ url = "http://127.0.0.1:{port}" }} to net get configured
assert configured.ok
send Send {{ particle = Quit {{ }} }} to net get r
assert r ∈ Bye
"#
            ),
        )
        .expect("write the quit client");
        assert!(
            run_to_end(&dir, mode, &quit, &format!("quit-{mode}")),
            "{mode}: Quit was not answered"
        );

        let deadline = Instant::now() + Duration::from_secs(20);
        let ended = loop {
            match child.try_wait().expect("poll the server") {
                Some(status) => break Some(status),
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                None => break None,
            }
        };
        match ended {
            Some(status) => assert!(status.success(), "{mode}: server exited with {status}"),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{mode}: the server did not end after Stop");
            }
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Several senders at once are all answered.
///
/// `net_server` accepts concurrently — a connection per thread, a slot per
/// request id — while dispatch into the program stays serial, because the host
/// drains on one thread and a handler may not re-enter another. So the socket
/// does not block and the answers still come back to the right senders. That
/// is what the number beside each push is for (`code_abi.h` item 15); the
/// handler's closed field list says it never reaches the program.
#[test]
fn several_senders_at_once_are_each_answered() {
    let dir = workspace("concurrent");
    let port = free_port();

    let server = dir.join("server.code");
    fs::write(
        &server,
        format!(
            r#"link "net_server.so" as net

Echo {{ n ∈ Any, app ∈ String ∪ Null }} =>
    return Echoed {{ n = n }}

send Config {{ port = {port} }} to net get c
assert c.ok
send Listen {{ }} to net get l
assert l.ok
"#
        ),
    )
    .expect("write the server");

    let mut child = start(&dir, "run", &server, "server");
    await_listening(port, &mut child);

    // Compiled once, run many times over: each sender asserts on its own
    // number coming back, so a crossed answer fails the run.
    let senders: Vec<u32> = (1..=6).collect();
    let exes: Vec<PathBuf> = senders
        .iter()
        .map(|n| {
            let source = dir.join(format!("send-{n}.code"));
            fs::write(
                &source,
                format!(
                    r#"link "net_client.so" as net
send Config {{ url = "http://127.0.0.1:{port}/a" }} to net get configured
assert configured.ok
send Send {{ particle = Echo {{ n = {n} }} }} to net get r
assert r ∈ Echoed
assert r.n = {n}
"#
                ),
            )
            .expect("write a sender");
            let exe = dir.join(format!("send-{n}"));
            code::compile_file(&source, code::BuildTarget::Exe, &exe, false).expect("compile");
            exe
        })
        .collect();

    let running: Vec<Child> = exes
        .iter()
        .map(|exe| {
            Command::new(exe)
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn a sender")
        })
        .collect();

    for (n, mut sender) in senders.iter().zip(running) {
        let status = sender.wait().expect("wait for a sender");
        assert!(
            status.success(),
            "sender {n} did not get its own answer back"
        );
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}

/// A connection that never finishes its frame must not hold the program open.
///
/// This is the other side of counting connections in `IN_FLIGHT`. Counting is
/// what lets a handler call `Stop` and still have its answer reach the caller
/// — the accept loop stops, but the program stays alive while a reply is
/// owed. Taken alone that hands any client a way to pin the process for ever:
/// connect, say nothing, and the count never comes back down.
///
/// So the socket read is bounded by the same `response_timeout_seconds` that
/// bounds waiting for the program. Here one connection stalls, a second sends
/// `Quit` — whose handler calls `Stop` — and the program has to end anyway.
/// Without the read timeout it runs until this test's patience does.
#[test]
fn a_stalled_connection_cannot_hold_the_program_open() {
    use std::io::Write;
    use std::net::TcpStream;

    let dir = workspace("stalled");
    let port = free_port();

    let server = dir.join("server.code");
    fs::write(
        &server,
        format!(
            r#"link "net_server.so" as net

Quit {{ app ∈ String ∪ Null }} =>
    send Stop {{ }} to net get s
    assert s.ok
    return Bye {{ }}

send Config {{ port = {port}, response_timeout_seconds = 2 }} to net get c
assert c.ok
send Listen {{ }} to net get l
assert l.ok
"#
        ),
    )
    .expect("write the server");

    let mut child = start(&dir, "run", &server, "server-stalled");
    await_listening(port, &mut child);

    // Connect and say nothing, holding it open for longer than the test.
    let _stalled = TcpStream::connect(("127.0.0.1", port)).expect("open a stalled connection");

    // A second connection asks it to quit, written the way net_client does:
    // a POST whose body is the particle. By hand here rather than through the
    // module, because the point is that the *stalled* one is not in the way.
    let mut quit = TcpStream::connect(("127.0.0.1", port)).expect("open the quit connection");
    let body = br#"{"_class":"Quit"}"#;
    let head = format!(
        "POST / HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    quit.write_all(head.as_bytes())
        .and_then(|()| quit.write_all(body))
        .expect("send Quit");

    // The stall is 2s of read timeout, so this is generous without being
    // indistinguishable from hanging.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait().expect("poll the server") {
            Some(status) => {
                assert!(status.success(), "the server exited badly: {status}");
                break;
            }
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("a stalled connection kept the program alive past Stop");
            }
        }
    }
}

/// A base module serving a request over the door reaches a linked module,
/// and that module asks the base a question through a furnished module
/// while the request is still being served — which re-enters the base's
/// handlers from inside a frame that is blocked in the module's dispatch.
///
/// This is the shape a host takes: door → base `Impulse` → held program →
/// its membrane → base `Module`. It crashed with a double free
///  (the interpreter's frames held `&mut` on the environment and
/// the callback derived a second one) and was not covered by any fixture,
/// because every hosting fixture drove the base from its own top level and
/// never from the door.
#[test]
fn a_linked_module_asks_its_base_back_while_the_base_is_serving() {
    let dir = workspace("askback-door");
    let membrane = build_module("membrane");
    modules::place(&membrane, dir.join("membrane.so")).expect("copy membrane.so");

    // The held program: its door is a membrane, and it logs while served.
    let held = dir.join("held.code");
    fs::write(
        &held,
        r#"link "membrane.so" as server

Impulse { token ∈ String, particle ∈ Particle, … } =>
    send Log { source = "held", level = "Info", message = "served " + particle._class } to server get logged
    return Served { logged = logged }

send Listen to server
"#,
    )
    .expect("write the held program");
    code::compile_file(
        &held,
        code::BuildTarget::Shared,
        &dir.join("held.so"),
        false,
    )
    .expect("build the held program");

    for mode in ["run", "build"] {
        let port = free_port();
        let base = dir.join(format!("base-{mode}.code"));
        fs::write(
            &base,
            format!(
                r#"link "net_server.so" as net

lines = []
held = null

Offer {{ app ∈ String ∪ Null, name ∈ String }} =>
    if name = "membrane", return Offered {{ }}
    return Own {{ }}

Module {{ app ∈ String ∪ Null, name ∈ String, particle ∈ Particle }} =>
    if particle._class = "Listen", return ListenResult {{ ok = true, port = 0 }}
    if particle._class = "Log"
        lines += [particle.message]
        return Logged {{ ok = true }}
    return Denied {{ }}

Impulse {{ token ∈ String, app ∈ String ∪ Null, particle ∈ Particle, … }} =>
    if app = "lines", return Lines {{ items = lines }}
    target = held
    send Impulse {{ token = token, particle = particle }} to target get answer
    return answer

Hold {{ app ∈ String ∪ Null }} =>
    link "./held.so" as opened
    held = opened
    return Held {{ }}

send Hold {{ }} to this
send Config {{ port = {port} }} to net get c
assert c.ok
send Listen {{ }} to net get l
assert l.ok
"#
            ),
        )
        .expect("write the base");

        let mut child = start(&dir, mode, &base, &format!("base-{mode}"));
        await_listening(port, &mut child);

        let client = dir.join(format!("client-{mode}.code"));
        fs::write(
            &client,
            format!(
                r#"link "net_client.so" as net
send Config {{ url = "http://127.0.0.1:{port}/held" }} to net get c
assert c.ok
| Several requests, each of which logs from inside being served.
send Send {{ particle = Impulse {{ token = "t", particle = Ping {{ }} }} }} to net get one
assert one ∈ Served
assert one.logged ∈ Logged
send Send {{ particle = Impulse {{ token = "t", particle = Ping {{ }} }} }} to net get two
assert two ∈ Served
send Send {{ particle = Impulse {{ token = "t", particle = Ping {{ }} }} }} to net get three
assert three ∈ Served
link new "net_client.so" as asker
send Config {{ url = "http://127.0.0.1:{port}/lines" }} to asker get c2
send Send {{ particle = Impulse {{ token = "t", particle = Lines {{ }} }} }} to asker get kept
assert kept ∈ Lines
assert kept.items = ["served Ping", "served Ping", "served Ping"]
"#
            ),
        )
        .expect("write the client");

        let ok = run_to_end(&dir, "run", &client, "client");
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            ok,
            "{mode}: the base did not survive a linked module asking back while serving"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
