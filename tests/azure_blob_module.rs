// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The `azure_blob` module, against a real Azure Blob endpoint.
//!
//! The same round trip `tests/blob_storage_module.rs` drives, deliberately:
//! the two modules answer the same particles, so the case that proves one
//! should read as the case that proves the other. What differs is the setup
//! particle and the store behind it.
//!
//! Runs only when one is reachable: set `AZURE_BLOB_CONNECTION_STRING` and
//! `AZURE_BLOB_CONTAINER`. Azurite is what CI wires up and what a laptop can
//! run in one container; a machine without one skips this cleanly.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

#[path = "support/modules.rs"]
mod modules;

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn build_module() -> PathBuf {
    modules::build_so("azure_blob")
}

#[test]
fn round_trip_against_a_real_azure_endpoint() {
    let (Ok(connection), Ok(container)) = (
        env::var("AZURE_BLOB_CONNECTION_STRING"),
        env::var("AZURE_BLOB_CONTAINER"),
    ) else {
        eprintln!(
            "skipping azure_blob_module: set AZURE_BLOB_CONNECTION_STRING/AZURE_BLOB_CONTAINER to run it"
        );
        return;
    };

    let dir = std::env::temp_dir().join(format!("code-azblob-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    modules::place(build_module(), dir.join("azure_blob.so")).expect("copy azure_blob.so");

    // A prefix unique to this run, cleaned at both ends.
    let p = format!("codetest/{}/", std::process::id());
    let program = format!(
        r#"link "azure_blob.so" as blobs

send Config {{
    bucket = "{container}", connection_string = "{connection}", create = true
}} to blobs get c
assert c.ok

send Delete {{ key = "{p}a.txt" }} to blobs
send Delete {{ key = "{p}b.bin"  }} to blobs

send Get {{ key = "{p}a.txt" }} to blobs get g0
assert g0.found = false

send Put {{ key = "{p}a.txt", data = "hello object", content_type = "text/plain" }} to blobs get put
assert put.key = "{p}a.txt"

send Get {{ key = "{p}a.txt" }} to blobs get g
assert g.found
assert g.data = "hello object"
assert g.content_type = "text/plain"

send Put {{ key = "{p}b.bin", data = "aGVsbG8=", base64 = true }} to blobs
send Get {{ key = "{p}b.bin" }} to blobs get gb
assert gb.data = "hello"
send Get {{ key = "{p}b.bin", base64 = true }} to blobs get gb64
assert gb64.data = "aGVsbG8="

send List {{ prefix = "{p}" }} to blobs get l
assert l.count = 2
assert l.keys = ["{p}a.txt", "{p}b.bin"]

send Delete {{ key = "{p}a.txt" }} to blobs get d
assert d.existed
send Delete {{ key = "{p}a.txt" }} to blobs get d2
assert d2.existed = false
send Delete {{ key = "{p}b.bin" }} to blobs
"#
    );

    for mode in ["run", "build"] {
        let source = dir.join(format!("{mode}.code"));
        fs::write(&source, &program).expect("write program");
        let ok = if mode == "run" {
            Command::new(env!("CARGO_BIN_EXE_code"))
                .args(["run", source.to_str().unwrap()])
                .current_dir(&dir)
                .status()
                .expect("spawn code run")
                .success()
        } else {
            let exe = dir.join(mode);
            code::compile_file(&source, code::BuildTarget::Exe, &exe, false).expect("compile");
            Command::new(&exe)
                .current_dir(&dir)
                .status()
                .expect("spawn compiled program")
                .success()
        };
        assert!(ok, "{mode} mode: the Azure round trip exited non-zero");
    }

    let _ = fs::remove_dir_all(&dir);
}
