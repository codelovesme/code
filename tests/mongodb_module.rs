// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The `mongodb` module, against a real database.
//!
//! `tests/mongodb_error_paths.code` covers everything that needs no server.
//! This drives the full CRUD round trip — but only when a MongoDB is
//! reachable: set `MONGO_URI` (a `docker run -p 27017:27017 mongo` will do)
//! and it runs, otherwise it prints why and returns. CI wires it up with a
//! service container; a laptop without one skips it cleanly.

#![cfg(all(feature = "llvm", feature = "native-modules"))]

#[path = "support/modules.rs"]
mod modules;

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn build_module() -> PathBuf {
    modules::build_so("mongodb")
}

#[test]
fn crud_round_trip_against_a_real_mongodb() {
    let Ok(uri) = env::var("MONGO_URI") else {
        eprintln!("skipping mongodb_module: set MONGO_URI to run it");
        return;
    };

    let dir = std::env::temp_dir().join(format!("code-mongodb-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    modules::place(build_module(), dir.join("mongodb.so")).expect("copy mongodb.so");

    // One database per test run, dropped at both ends, so two runs (or the
    // two output modes) never see each other's rows.
    let db = format!("code_test_{}", std::process::id());
    let program = format!(
        r#"link "mongodb.so" as db

send Config {{ url = "{uri}", database = "{db}" }} to db get c
assert c ∈ ConfigResult
assert c.ok

send Drop {{ collection = "users" }} to db
send Drop {{ collection = "state" }} to db

| key/value, types preserved
send Store {{ key = "prefs", value = {{ theme = "dark", n = 3, tags = ["a", "b"] }} }} to db get s
assert s.key = "prefs"
send Fetch {{ key = "prefs" }} to db get f
assert f.found
assert f.value = {{ theme = "dark", n = 3, tags = ["a", "b"] }}
send Fetch {{ key = "missing" }} to db get miss
assert miss.found = false
assert miss.value = null
send Delete {{ key = "prefs" }} to db get d
assert d.existed
send Delete {{ key = "prefs" }} to db get d2
assert d2.existed = false

| documents
send InsertMany {{ collection = "users", docs = [
    {{ name = "ada", age = 36, role = "admin" }}
    {{ name = "bob", age = 29, role = "user" }}
    {{ name = "cy",  age = 41, role = "user" }}
] }} to db get im
assert im.count = 3

send Insert {{ collection = "users", doc = {{ _id = "deb", name = "deb", age = 22, role = "user" }} }} to db get ins
assert ins.id ≠ ""

send EnsureIndex {{ collection = "users", name = "role_age", keys = {{ role = 1, age = -1 }} }} to db get indexed
assert indexed.ok
send ReplaceOne {{ collection = "users", filter = {{ _id = ins.id, age = 22 }}, doc = {{ _id = ins.id, name = "deb", age = 23, role = "user" }} }} to db get replaced
assert replaced.matched = 1
send ReplaceOne {{ collection = "users", filter = {{ _id = ins.id, age = 22 }}, doc = {{ _id = ins.id, name = "deb", age = 24, role = "user" }} }} to db get stale
assert stale.matched = 0
send DeleteOne {{ collection = "users", filter = {{ _id = ins.id }} }} to db get removed
assert removed.deleted = 1
send Insert {{ collection = "users", doc = {{ name = "deb", age = 22, role = "user" }} }} to db

send Count {{ collection = "users" }} to db get n
assert n.count = 4
send Count {{ collection = "users", filter = {{ role = "user" }} }} to db get n2
assert n2.count = 3

send Find {{ collection = "users", filter = {{ role = "user" }}, sort = {{ age = 1 }}, limit = 2 }} to db get fr
assert fr.count = 2
assert fr.items[0].name = "deb"
assert fr.items[1].name = "bob"
assert fr.items[0].age = 22

send Drop {{ collection = "users" }} to db get last
assert last.dropped

send EnsureIndex {{ collection = "ephemeral", name = "expiry", keys = {{ expires_at = 1 }}, expire_after_seconds = 0 }} to db get ttl
assert ttl.ok
send Insert {{ collection = "ephemeral", doc = {{ expires_at = {{ "\$date_ms" = 1760000000000 }} }} }} to db get dated
assert dated.id ≠ ""
send Drop {{ collection = "ephemeral" }} to db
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
        assert!(ok, "{mode} mode: the CRUD program exited non-zero");
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Two links of mongodb, each to its own database, from one image
/// (`code_abi.h` item 13): what one stores the other does not
/// see, and the process holds no copy of the module's file.
#[test]
fn two_links_are_two_connections_from_one_image() {
    let Ok(uri) = env::var("MONGO_URI") else {
        eprintln!("skipping mongodb_module instances: set MONGO_URI to run it");
        return;
    };
    let dir = std::env::temp_dir().join(format!("code-mongodb-instances-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    modules::place(build_module(), dir.join("mongodb.so")).expect("copy mongodb.so");
    let a = format!("code_test_a_{}", std::process::id());
    let b = format!("code_test_b_{}", std::process::id());
    let program = format!(
        r#"link "mongodb.so" as one
link new "mongodb.so" as two

send Config {{ url = "{uri}", database = "{a}" }} to one get c1
assert c1.ok
send Config {{ url = "{uri}", database = "{b}" }} to two get c2
assert c2.ok
send Drop {{ collection = "state" }} to one
send Drop {{ collection = "state" }} to two

send Store {{ key = "who", value = "one" }} to one get s
assert s.key = "who"
send Fetch {{ key = "who" }} to two get elsewhere
assert elsewhere.found = false
send Fetch {{ key = "who" }} to one get here
assert here.value = "one"

send Drop {{ collection = "state" }} to one
send Drop {{ collection = "state" }} to two
"#
    );
    let source = dir.join("instances.code");
    fs::write(&source, program).expect("write program");
    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", "--interpret"])
        .arg(&source)
        .output()
        .expect("run interpreter");
    assert!(
        interpreted.status.success(),
        "interpreted: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    let bin = dir.join("instances");
    code::compile_file(&source, code::BuildTarget::Exe, &bin, true).expect("compile");
    let out = Command::new(&bin).output().expect("run compiled");
    assert!(
        out.status.success(),
        "compiled: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A way to the database that turns everyone away for two seconds after the
/// first caller, and lets them through from then on. The port it is on.
fn away_at_first(database: String) -> u16 {
    use std::io::copy;
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    let door = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = door.local_addr().expect("read bound port").port();
    std::thread::spawn(move || {
        let mut first = None;
        for caller in door.incoming().flatten() {
            if first.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(2) {
                let _ = caller.shutdown(Shutdown::Both);
                continue;
            }
            let there = TcpStream::connect(&database).expect("reach the real database");
            for (mut from, mut to) in [
                (caller.try_clone().unwrap(), there.try_clone().unwrap()),
                (there, caller),
            ] {
                std::thread::spawn(move || {
                    let _ = copy(&mut from, &mut to);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
        }
    });
    port
}

/// The program starts before its database: `Config` says so, and what is
/// asked once the database is there works without another `Config`.
#[test]
fn a_database_that_comes_later_is_found() {
    let Ok(uri) = env::var("MONGO_URI") else {
        eprintln!("skipping mongodb_module later: set MONGO_URI to run it");
        return;
    };
    let dir = std::env::temp_dir().join(format!("code-mongodb-later-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    modules::place(build_module(), dir.join("mongodb.so")).expect("copy mongodb.so");

    // mongodb://[who@]host[:port][/database][?options]
    let rest = uri
        .strip_prefix("mongodb://")
        .expect("a mongodb:// address");
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (who, host) = match rest[..end].rfind('@') {
        Some(at) => rest[..end].split_at(at + 1),
        None => ("", &rest[..end]),
    };
    let database = match host.contains(':') {
        true => host.to_string(),
        false => format!("{host}:27017"),
    };
    let port = away_at_first(database);
    let mut later = format!("mongodb://{who}127.0.0.1:{port}{}", &rest[end..]);
    if !later.contains('?') {
        later.push_str(if rest[end..].is_empty() { "/?" } else { "?" });
    } else {
        later.push('&');
    }
    later.push_str("directConnection=true&serverSelectionTimeoutMS=400");

    let program = format!(
        r#"link "mongodb.so" as db

send Config {{ url = "{later}", database = "code_test_later" }} to db get set
assert set ∈ Exception

tries = 0
there = false
loop
    send Fetch {{ key = "nothing" }} to db get found
    if found ∉ Exception, there = true
    tries += 1
    if there or tries = 50, break
assert there
"#
    );
    let source = dir.join("later.code");
    fs::write(&source, program).expect("write program");
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", "--interpret"])
        .arg(&source)
        .output()
        .expect("run it");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}
