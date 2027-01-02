// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Ports for tests that start a server.

use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};

/// A port nothing is listening on, never the same one twice in a test program.
///
/// Below 32768, where no system takes the port of an outgoing connection
/// from. One the system chose (`bind` to zero) comes from that range: between
/// letting it go and the server's start, any connection on the machine could
/// take it, and the server then could not listen.
pub fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    // Test programs run side by side: each begins somewhere else.
    let first = std::process::id().wrapping_mul(97);
    loop {
        let step = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = 20_000 + (first.wrapping_add(step) % 12_000) as u16;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}
