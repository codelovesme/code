// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Ports for tests that start a server.

use std::collections::HashSet;
use std::net::TcpListener;
use std::sync::Mutex;

/// A port nothing is listening on: bind zero, read what the OS chose, let go.
///
/// Never the same one twice in a test program. What was let go may be handed
/// out again at once, and tests run side by side: two of them then spoke to
/// one server, and the one whose server was still starting saw the other's
/// go away.
pub fn free_port() -> u16 {
    static GIVEN: Mutex<Option<HashSet<u16>>> = Mutex::new(None);
    loop {
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind loopback")
            .local_addr()
            .expect("read bound port")
            .port();
        let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
        if given.get_or_insert_with(HashSet::new).insert(port) {
            return port;
        }
    }
}
