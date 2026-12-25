// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The `http_server` module, answered by a real client.
//!
//! A `.code` fixture cannot test this. The program has to still be running
//! when the request arrives, and it cannot make the request itself: a
//! self-request would block inside `http_client`'s dispatch, and the drain
//! that would deliver the `Request` to a handler only runs between the
//! program's own statements — so the program would be waiting for a handler
//! that cannot start until the request it is blocked on finishes. That is a
//! property of a single-threaded program, not a bug in the module. Hence a
//! client from outside the process, which is what this file is.
//!
//! Both output modes, because a module is exactly where `code run` and
//! `code build` differ most.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

#[path = "support/cpu.rs"]
mod cpu;
#[path = "support/modules.rs"]
mod modules;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

/// Build the module and return the `.so`'s path.
fn build_module() -> PathBuf {
    modules::build_so("http_server")
}

/// A port nothing is listening on: bind zero, read what the OS chose, let go.
/// The window between letting go and the program binding it is a race in
/// principle; in practice the program `assert`s that its `Listen` succeeded,
/// so losing that race is a loud failure rather than a confusing one.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind loopback")
        .local_addr()
        .expect("read bound port")
        .port()
}

/// One request, one response, spoken by hand — a dependency-free client for a
/// server that promises `Connection: close` and nothing else.
fn request(port: u16, method: &str, path: &str, body: &str) -> String {
    request_with(port, method, path, &[], body)
}

/// `request`, plus extra header lines (`("Authorization", "Bearer x")`).
fn request_with(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> String {
    // Generous on purpose: `code run` builds the program before it starts,
    // and under a full parallel test run that took longer than the 10 s this
    // used to allow (2026-10-24). A working run still connects the moment
    // the server is up; only a broken one waits this long.
    let deadline = Instant::now() + Duration::from_secs(60);
    let extra: String = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut stream) => {
                let request = format!(
                    "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(request.as_bytes()).expect("write request");
                stream.flush().expect("flush");
                let mut response = String::new();
                match stream.read_to_string(&mut response) {
                    Ok(_) => return response,
                    // Not the program: `free_port`'s listener lives on for a
                    // moment in a child another test is starting, between
                    // its fork and its exec, and takes the connection. A
                    // server that resets every time still fails this.
                    Err(e)
                        if e.kind() == std::io::ErrorKind::ConnectionReset
                            && response.is_empty()
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(25))
                    }
                    Err(e) => panic!("read response: {e}"),
                }
            }
            // The program is still starting: `Listen` happens a few
            // statements in, and the compiled binary has to be exec'd first.
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            Err(e) => panic!("could not reach the program's server on {port}: {e}"),
        }
    }
}

fn status_of(response: &str) -> u16 {
    response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

fn body_of(response: &str) -> String {
    response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default()
}

/// Runs `program` under both output modes, handing each a fresh port, and
/// calls `check` with the port and the program's pid while it is up. The pid
/// is for the one test that asks what the process *costs* rather than what it
/// answers. The program is killed after — it is a daemon, and the only way it
/// ends.
fn serving(tag: &str, program: &str, check: impl Fn(u16, u32)) {
    let dir = std::env::temp_dir().join(format!("code-http-server-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    // Beside the program: `link` resolves against the linking file's own
    // directory first, so this needs no install and no search path.
    fs::copy(build_module(), dir.join("http_server.so")).expect("copy http_server.so");

    for mode in ["run", "build"] {
        let port = free_port();
        let source = dir.join(format!("{mode}.code"));
        fs::write(&source, program.replace("PORT", &port.to_string())).expect("write program");

        let mut child: Child = if mode == "run" {
            Command::new(env!("CARGO_BIN_EXE_code"))
                .arg("run")
                .arg(&source)
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn code run")
        } else {
            let exe = dir.join(mode);
            code::compile_file(&source, code::BuildTarget::Exe, &exe, false).expect("compile");
            Command::new(&exe)
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn the compiled program")
        };

        check(port, child.id());

        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_handlers_return_value_is_the_http_response() {
    // No `Respond`, no request id: the handler answers by returning, exactly
    // as it would to any other particle. The id the module needs to match an
    // answer to a request never reaches the program at all.
    let program = r#"link "http_server.so" as srv

Request { method, path, query, body, … } =>
    if path = "/echo"
        return Response { status = 201, body = body }
    if path = "/query"
        return Response { status = 200, body = query }
    return Response { status = 200, body = "$method $path" }

emit Config { port = PORT } to srv get c
assert c.ok
emit Listen { } to srv get l
assert l.ok
assert l.port = PORT

loop, assert true
"#;
    serving("answers", program, |port, _pid| {
        let r = request(port, "GET", "/hello", "");
        assert_eq!(status_of(&r), 200);
        assert_eq!(body_of(&r), "GET /hello");

        // A body arrives, and the status the handler chose is the status sent.
        let r = request(port, "POST", "/echo", "ping");
        assert_eq!(status_of(&r), 201);
        assert_eq!(body_of(&r), "ping");

        // The query is handed over raw, split from the path.
        let r = request(port, "GET", "/query?a=1&b=2", "");
        assert_eq!(body_of(&r), "a=1&b=2");

        // Still serving after all of that: one request at a time, but not one
        // request only.
        let r = request(port, "GET", "/again", "");
        assert_eq!(body_of(&r), "GET /again");
    });
}

#[test]
fn a_late_answer_does_not_reach_the_next_caller() {
    // The first request outlives its timeout and its caller is told 504. What
    // the handler then answers belongs to nobody: it used to be handed to
    // whoever was waiting by then, somebody else's answer with a 200 on it.
    let program = r#"link "http_server.so" as srv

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
"#;
    serving("late", program, |port, _pid| {
        assert_eq!(status_of(&request(port, "GET", "/slow", "")), 504);
        for path in ["/one", "/two"] {
            let r = request(port, "GET", path, "");
            assert_eq!(status_of(&r), 200);
            assert_eq!(body_of(&r), format!("for {path}"));
        }
    });
}

#[test]
fn request_headers_reach_the_handler_by_lowercased_name() {
    // A gateway pattern: read a bearer token off the request and answer
    // differently for it. Header names are lowercased; a repeat is joined.
    let program = r#"link "http_server.so" as srv

Request { method, path, headers, … } =>
    if path = "/whoami"
        if headers.authorization = "Bearer let-me-in"
            return Response { status = 200, body = "welcome" }
        return Response { status = 401, body = "no" }
    if path = "/type"
        if headers["content-type"] = "application/json"
            return Response { status = 200, body = "json" }
        return Response { status = 200, body = "other" }
    if path = "/accept"
        if headers.accept = "text/html, application/json"
            return Response { status = 200, body = "joined" }
        return Response { status = 200, body = "not joined" }
    return Response { status = 200, body = "ok" }

emit Config { port = PORT } to srv get c
emit Listen { } to srv get l
assert l.ok

loop, assert true
"#;
    serving("headers", program, |port, _pid| {
        let r = request_with(
            port,
            "GET",
            "/whoami",
            &[("Authorization", "Bearer let-me-in")],
            "",
        );
        assert_eq!(status_of(&r), 200);
        assert_eq!(body_of(&r), "welcome");

        // Same header, name sent in a different case — still found.
        let r = request_with(
            port,
            "GET",
            "/whoami",
            &[("AUTHORIZATION", "Bearer nope")],
            "",
        );
        assert_eq!(status_of(&r), 401);

        let r = request_with(port, "GET", "/whoami", &[], "");
        assert_eq!(status_of(&r), 401);

        let r = request_with(
            port,
            "POST",
            "/type",
            &[("Content-Type", "application/json")],
            "{}",
        );
        assert_eq!(body_of(&r), "json");

        // A header sent twice is joined with ", ".
        let r = request_with(
            port,
            "GET",
            "/accept",
            &[("Accept", "text/html"), ("Accept", "application/json")],
            "",
        );
        assert_eq!(body_of(&r), "joined");
    });
}

/// A handler that failed did not handle the request, and the client is told
/// so — without what went wrong, which is the program's own business. What
/// is not an `Exception` is answered as before.
#[test]
fn a_handler_that_fails_is_a_500_that_does_not_say_why() {
    let program = r#"link "http_server.so" as srv

Request { path, … } =>
    if path = "/fails"
        x = 1 / 0
        return Response { status = 200, body = "never reached" }
    if path = "/returned"
        return Exception { source = "shop", message = "secret", status = 200, body = "secret" }
    if path = "/other"
        return Done { ok = true }
    if path = "/"
        return Response { body = "fine" }

emit Config { port = PORT } to srv get _
emit Listen {} to srv get l
assert l.ok = true
"#;
    serving("failed", program, |port, _| {
        for (path, status, body) in [
            ("/fails", 500, ""),
            ("/returned", 500, ""),
            ("/other", 200, ""),
            // Ending without a `return` answers null: nobody claimed it.
            ("/unclaimed", 404, ""),
            // The server is still there after a failure.
            ("/", 200, "fine"),
        ] {
            let response = request(port, "GET", path, "");
            assert_eq!(status_of(&response), status, "{path}: {response}");
            assert_eq!(body_of(&response), body, "{path}: {response}");
        }
    });
}

#[test]
fn no_handler_is_a_404_rather_than_a_hang() {
    // A program that links the server and never handles `Request`. The push
    // finds no handler, the host answers null, and the module turns that into
    // the status that means "nobody claimed this".
    let program = r#"link "http_server.so" as srv

emit Config { port = PORT } to srv get c
emit Listen { } to srv get l
assert l.ok

loop, assert true
"#;
    serving("unhandled", program, |port, _pid| {
        let r = request(port, "GET", "/anything", "");
        assert_eq!(status_of(&r), 404);
    });
}

#[test]
fn config_is_frozen_once_listening() {
    // A `Config` sent *after* `Listen` is an `Exception`, not a silent no-op
    // — the socket is already bound, so the new config would be a lie. The
    // program `assert`s that itself, so a regression fails the run before any
    // request is made.
    let program = r#"link "http_server.so" as srv

Request { method, path, … } =>
    return Response { status = 200, body = "up" }

emit Config { port = PORT } to srv get c
assert c.ok
emit Listen { } to srv get l
assert l.ok

emit Config { port = 1 } to srv get late
assert late is Exception

loop, assert true
"#;
    serving("config-frozen", program, |port, _pid| {
        assert_eq!(status_of(&request(port, "GET", "/", "")), 200);
    });
}

/// The shape an application actually writes: **no keep-alive loop at all.**
///
/// `Listen` starts a thread, this module answers `code_module_serving` while
/// that thread is alive, and the host keeps the program up for exactly that
/// long — the same rule a JVM follows for a non-daemon thread. So the program
/// ends after `assert l.ok` and yet goes on serving.
///
/// Idle cost is asserted as a fraction of wall time, with a wide margin: the
/// host parks on its own queue, so an idle server is at about 1% of a core,
/// and anything under a quarter is unambiguous while staying immune to a busy
/// machine.
#[test]
fn a_program_with_no_loop_keeps_serving_while_the_module_does() {
    let program = r#"link "http_server.so" as srv

Request { method, path, query, body, … } =>
    return Response { status = 200, body = "pong" }

emit Config { port = PORT } to srv get c
assert c.ok
emit Listen { } to srv get l
assert l.ok
"#;
    serving("no-loop", program, |port, pid| {
        assert_eq!(status_of(&request(port, "GET", "/", "")), 200);

        let window = Duration::from_secs(2);
        let before = cpu::cpu_seconds(pid);
        thread::sleep(window);
        let used = cpu::cpu_seconds(pid) - before;

        assert!(
            used < window.as_secs_f64() * 0.25,
            "an idle server burned {used:.2}s of CPU over {:.0}s of doing nothing — \
             it is spinning rather than parked",
            window.as_secs_f64()
        );

        // Still serving after two seconds of being left alone: the host went
        // back to waiting rather than falling out of it.
        assert_eq!(status_of(&request(port, "GET", "/still-here", "")), 200);
    });
}

/// `Stop` is how such a program ends: it stops the accept thread, the module
/// stops answering `code_module_serving`, and the host lets `main` finish.
/// Without it a loop-less program would have no way to shut itself down.
#[test]
fn stop_ends_the_program_by_itself() {
    let program = r#"link "http_server.so" as srv

Request { method, path, query, body, … } =>
    if path = "/quit"
        emit Stop { } to srv get s
        assert s.ok
        return Response { status = 200, body = "bye" }
    return Response { status = 200, body = "pong" }

emit Config { port = PORT } to srv get c
assert c.ok
emit Listen { } to srv get l
assert l.ok
"#;

    let dir = std::env::temp_dir().join(format!("code-http-stop-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    fs::copy(build_module(), dir.join("http_server.so")).expect("copy http_server.so");

    for mode in ["run", "build"] {
        let port = free_port();
        let source = dir.join(format!("{mode}.code"));
        fs::write(&source, program.replace("PORT", &port.to_string())).expect("write program");

        let mut child: Child = if mode == "run" {
            Command::new(env!("CARGO_BIN_EXE_code"))
                .arg("run")
                .arg(&source)
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn code run")
        } else {
            let exe = dir.join(mode);
            code::compile_file(&source, code::BuildTarget::Exe, &exe, false).expect("compile");
            Command::new(&exe)
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn the compiled program")
        };

        // Serving before, answered the shutdown request, gone after.
        assert_eq!(status_of(&request(port, "GET", "/", "")), 200, "{mode}");
        assert_eq!(body_of(&request(port, "GET", "/quit", "")), "bye", "{mode}");

        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            match child.try_wait().expect("poll the child") {
                Some(status) => break Some(status),
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                None => break None,
            }
        };
        match status {
            Some(status) => assert!(status.success(), "{mode}: exited with {status}"),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{mode}: the program did not end after Stop");
            }
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

/// One request, its whole response as bytes — for a body that is not text.
fn request_bytes(port: u16, path: &str) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut stream) => {
                let request =
                    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
                stream.write_all(request.as_bytes()).expect("write request");
                let mut response = Vec::new();
                stream.read_to_end(&mut response).expect("read response");
                return response;
            }
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            Err(e) => panic!("could not reach the program's server on {port}: {e}"),
        }
    }
}

#[test]
fn a_body_base64_answer_is_sent_as_its_bytes() {
    // Audio, an image: bytes a text cannot hold (a text ends at its first
    // zero byte). `body_base64` is decoded and sent exactly; text that is
    // not base64 is the program's mistake, answered 500 and logged.
    let program = r#"link "http_server.so" as srv

Request { path, … } =>
    if path = "/bad"
        return Response { body_base64 = "not base64!" }
    return Response { content_type = "audio/wav", body_base64 = "UklGRgAAAf/+LWVuZA==" }

emit Config { port = PORT } to srv get c
emit Listen { } to srv get l
assert l.ok

loop, assert true
"#;
    serving("binary", program, |port, _pid| {
        let r = request_bytes(port, "/sound");
        let split = r.windows(4).position(|w| w == b"\r\n\r\n").expect("a head") + 4;
        let head = String::from_utf8_lossy(&r[..split]);
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(head.contains("Content-Type: audio/wav"), "{head}");
        assert!(head.contains("Content-Length: 13"), "{head}");
        assert_eq!(&r[split..], b"RIFF\x00\x00\x01\xff\xfe-end");

        let r = request(port, "GET", "/bad", "");
        assert_eq!(status_of(&r), 500);
        assert!(body_of(&r).contains("not base64"), "{r}");
    });
}
