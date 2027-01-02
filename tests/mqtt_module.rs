// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The `mqtt` module against a broker — a small one written here, since a
//! test that needs Mosquitto running is a test nobody runs. It speaks just
//! enough MQTT 3.1.1 for one client: CONNECT, SUBSCRIBE (answered, and
//! followed by one retained message), PUBLISH (acknowledged, and echoed
//! back to the subscriber), PING and DISCONNECT.
//!
//! What the fixture proves: a subscription asked for before there is a
//! connection is made once there is one; `Status` says when the broker has
//! it; a retained message arrives marked so; a message the program
//! publishes comes back as the particle it named, on the program's own
//! thread; and `Disconnect` lets the program end. And the will: what
//! `Config` and `SetWill` say is what each CONNECT carries, a changed will
//! reconnects with every subscription asked for again, and the old
//! connection is ended with a DISCONNECT — so the broker never publishes a
//! will the program replaced.
//!
//! Both output modes, because a module is exactly where `code run` and
//! `code build` could differ.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

#[path = "support/modules.rs"]
mod modules;

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

fn build_module(name: &str) -> PathBuf {
    modules::build_so(name)
}

fn workspace(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-mqtt-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    modules::place(build_module("mqtt"), dir.join("mqtt.so")).expect("copy mqtt.so");
    dir
}

// --- the broker -----------------------------------------------------------

fn read_exact(s: &mut TcpStream, n: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// One packet: its type-and-flags byte and its body.
fn read_packet(s: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let first = read_exact(s, 1)?[0];
    let mut len = 0usize;
    let mut mult = 1usize;
    loop {
        let b = read_exact(s, 1)?[0];
        len += (b & 0x7f) as usize * mult;
        if b & 0x80 == 0 {
            break;
        }
        mult *= 128;
    }
    Some((first, read_exact(s, len)?))
}

fn write_packet(s: &mut TcpStream, first: u8, body: &[u8]) {
    let mut out = vec![first];
    let mut len = body.len();
    loop {
        let mut b = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            b |= 0x80;
        }
        out.push(b);
        if len == 0 {
            break;
        }
    }
    out.extend_from_slice(body);
    let _ = s.write_all(&out);
}

fn mqtt_string(text: &str) -> Vec<u8> {
    let mut v = (text.len() as u16).to_be_bytes().to_vec();
    v.extend_from_slice(text.as_bytes());
    v
}

fn publish_body(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = mqtt_string(topic);
    body.extend_from_slice(payload);
    body
}

/// What one connection told the broker: the will its CONNECT carried
/// (topic, payload, retain), and whether it ended with a DISCONNECT.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    will: Option<(String, String, bool)>,
    said_goodbye: bool,
    /// Still there after its DISCONNECT, for the broker to close.
    stayed: bool,
}

type Log = Arc<Mutex<Vec<Seen>>>;

fn take_string(body: &[u8], at: &mut usize) -> String {
    let len = u16::from_be_bytes([body[*at], body[*at + 1]]) as usize;
    let text = String::from_utf8_lossy(&body[*at + 2..*at + 2 + len]).into_owned();
    *at += 2 + len;
    text
}

/// The will out of a CONNECT body (MQTT 3.1.1: protocol name, level,
/// flags, keep-alive, then client id and — when flag 0x04 — will topic and
/// will message).
fn connect_will(body: &[u8]) -> Option<(String, String, bool)> {
    let mut at = 0;
    take_string(body, &mut at);
    let flags = body[at + 1];
    at += 4;
    take_string(body, &mut at);
    if flags & 0x04 == 0 {
        return None;
    }
    let topic = take_string(body, &mut at);
    let payload = take_string(body, &mut at);
    Some((topic, payload, flags & 0x20 != 0))
}

/// Serves one client until it disconnects or goes away. Publishes are
/// echoed straight back at QoS 0 — the client subscribed to everything
/// this test publishes, and a broker that checks filters is not the thing
/// under test.
fn serve(mut s: TcpStream, log: Log) {
    s.set_read_timeout(Some(Duration::from_secs(20))).ok();
    let mut mine: Option<usize> = None;
    while let Some((first, body)) = read_packet(&mut s) {
        match first >> 4 {
            1 => {
                let mut seen = log.lock().unwrap();
                seen.push(Seen {
                    will: connect_will(&body),
                    said_goodbye: false,
                    stayed: false,
                });
                mine = Some(seen.len() - 1);
                drop(seen);
                write_packet(&mut s, 0x20, &[0x00, 0x00]);
            }
            8 => {
                let pkid = [body[0], body[1]];
                write_packet(&mut s, 0x90, &[pkid[0], pkid[1], 0x01]);
                // What the broker kept for this filter: sent retained.
                write_packet(
                    &mut s,
                    0x31,
                    &publish_body("code/test/kept", b"from before"),
                );
            }
            10 => write_packet(&mut s, 0xB0, &[body[0], body[1]]),
            3 => {
                let qos = (first >> 1) & 0x03;
                let topic_len = u16::from_be_bytes([body[0], body[1]]) as usize;
                let topic = String::from_utf8_lossy(&body[2..2 + topic_len]).into_owned();
                let mut at = 2 + topic_len;
                if qos > 0 {
                    write_packet(&mut s, 0x40, &[body[at], body[at + 1]]);
                    at += 2;
                }
                let payload = body[at..].to_vec();
                write_packet(&mut s, 0x30, &publish_body(&topic, &payload));
            }
            12 => write_packet(&mut s, 0xD0, &[]),
            14 => {
                // Nothing comes after a DISCONNECT: a read that waits in
                // vain is a client still there, one that ends at once is a
                // client that hung up first.
                s.set_read_timeout(Some(Duration::from_millis(100))).ok();
                let stayed = s.read(&mut [0u8; 1]).is_err_and(|e| {
                    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
                });
                if let Some(i) = mine {
                    let mut seen = log.lock().unwrap();
                    seen[i].said_goodbye = true;
                    seen[i].stayed = stayed;
                }
                return;
            }
            _ => {}
        }
    }
}

fn broker() -> u16 {
    logged_broker().0
}

/// A broker, and what every connection to it said.
fn logged_broker() -> (u16, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("port").port();
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let for_thread = Arc::clone(&log);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = Arc::clone(&for_thread);
            thread::spawn(move || serve(stream, log));
        }
    });
    (port, log)
}

// --- the program ------------------------------------------------------------

fn fixture(port: u16) -> String {
    r#"link "mqtt.so" as bus

heard = []

Spoke { topic ∈ String, payload ∈ String, retained ∈ Boolean, from ∈ Any } =>
    heard += [{ topic = topic, payload = payload, retained = retained, from = from }]
    return Ack {}

send Config { url = "mqtt://127.0.0.1:PORT", username = "home", password = "secret" } to bus get c
assert c.ok
| A whole particle as `then`: its fields ride along with every message.
send Subscribe { topic = "code/test/#", then = { _class = "Spoke", from = "the house" } } to bus get s
assert s.ok

| Not connected yet: refused now, not queued.
send Publish { topic = "code/test/one", payload = "early" } to bus get early
assert early ∈ Exception

| The broker registers the filter; only then is a publish worth making.
spins = 0
ready = false
loop
    spins += 1
    send Status {} to bus get st
    if st.subscribed = ["code/test/#"]
        ready = st.connected
        break
    if spins > 4000000, break
assert ready

send Publish { topic = "code/test/one", payload = "hello" } to bus get p
assert p.ok

loop
    spins += 1
    if heard[1] ≠ null and heard[2] = null, break
    if spins > 8000000, break

| The retained message first, marked so; then our own, echoed.
assert heard[0].topic = "code/test/kept"
assert heard[0].payload = "from before"
assert heard[0].retained = true
assert heard[0].from = "the house"
assert heard[1].topic = "code/test/one"
assert heard[1].payload = "hello"
assert heard[1].retained = false

send Disconnect {} to bus get d
assert d.ok
"#
    .replace("PORT", &port.to_string())
}

fn run_to_end(dir: &Path, mode: &str, source: &Path) -> bool {
    let mut child = if mode == "run" {
        Command::new(env!("CARGO_BIN_EXE_code"))
            .arg("run")
            .arg(source)
            .current_dir(dir)
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn code run")
    } else {
        let exe = dir.join("program");
        code::compile_file(source, code::BuildTarget::Exe, &exe, false).expect("compile");
        Command::new(&exe)
            .current_dir(dir)
            .env("CODE_CHECK_LEAKS", "1")
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the compiled program")
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match child.try_wait().expect("poll") {
            Some(status) => return status.success(),
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{mode}: the program never finished — Disconnect did not let it end");
            }
        }
    }
}

#[test]
fn messages_come_back_as_the_particle_the_program_named() {
    let port = broker();
    let dir = workspace("round-trip");
    let source = dir.join("program.code");
    fs::write(&source, fixture(port)).expect("write fixture");
    for mode in ["run", "build"] {
        assert!(
            run_to_end(&dir, mode, &source),
            "{mode}: the fixture failed"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

fn will_fixture(port: u16) -> String {
    r#"link "mqtt.so" as bus

Spoke { topic ∈ String, payload ∈ String, retained ∈ Boolean } =>
    return Ack {}

| Waits until the broker holds the one filter again — after a SetWill the
| connection is new, and so is its subscription.
Settled =>
    spins = 0
    loop
        spins += 1
        send Status {} to bus get st
        if st.subscribed = ["code/test/#"] and st.connected, return Ready { ok = true }
        if spins > 4000000, return Ready { ok = false }

send Config { url = "mqtt://127.0.0.1:PORT", will = { topic = "boiler/mode", payload = "heat" } } to bus get c
assert c.ok
send Subscribe { topic = "code/test/#", then = "Spoke" } to bus get s
assert s.ok
send Settled to this get first
assert first.ok

| A will is one topic.
send SetWill { topic = "boiler/#", payload = "x" } to bus get filter
assert filter ∈ Exception
send SetWill { topic = "boiler/mode", payload = { mode = "heat" } } to bus get object_payload
assert object_payload ∈ Exception

send SetWill { topic = "boiler/mode", payload = "heat", retain = true } to bus get w
assert w ∈ WillSet
assert w.ok
send Settled to this get second
assert second.ok

send SetWill {} to bus get cleared
assert cleared.ok
send Settled to this get third
assert third.ok

send Disconnect {} to bus get d
assert d.ok
"#
    .replace("PORT", &port.to_string())
}

#[test]
fn a_will_rides_on_every_connect_and_a_replaced_one_is_never_left_behind() {
    let dir = workspace("will");
    let source = dir.join("program.code");
    for mode in ["run", "build"] {
        let (port, log) = logged_broker();
        fs::write(&source, will_fixture(port)).expect("write fixture");
        assert!(
            run_to_end(&dir, mode, &source),
            "{mode}: the fixture failed"
        );
        // The last goodbye is written by the broker thread after the program
        // has already ended: wait for it (300 ms was not always enough on a
        // busy macOS runner), up to a few seconds.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !log.lock().unwrap().last().is_some_and(|s| s.said_goodbye)
        {
            thread::sleep(Duration::from_millis(20));
        }
        let seen = log.lock().unwrap().clone();
        let will = |retain| Some(("boiler/mode".to_string(), "heat".to_string(), retain));
        assert_eq!(
            seen,
            vec![
                Seen {
                    will: will(false),
                    said_goodbye: true,
                    stayed: true
                },
                Seen {
                    will: will(true),
                    said_goodbye: true,
                    stayed: true
                },
                Seen {
                    will: None,
                    said_goodbye: true,
                    stayed: true
                },
            ],
            "{mode}: each connection's will, and a DISCONNECT before the next"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
