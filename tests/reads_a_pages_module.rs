// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A page's project holds only the browser's half of a module. `code check`
//! reads the module from it, so a file that links `dom` by its name is
//! checked like any other.

use std::path::Path;
use std::process::Command;

#[test]
fn check_reads_the_browsers_half_of_a_module() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a_pages_module");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("page.code");
    std::fs::write(&file, "link \"far\" as far\nsend Far to far\n").unwrap();
    let check = || {
        let out = Command::new(env!("CARGO_BIN_EXE_code"))
            .arg("check")
            .arg(&file)
            .env("HOME", &dir)
            .env_remove("CODE_MODULE_PATH")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let none = check();
    assert!(none.contains("far-wasm32.a"), "{none}");
    assert!(none.contains("none is there"), "{none}");

    // Found now: what is wrong with it is said of this file.
    std::fs::write(dir.join("far-wasm32.a"), b"not an archive").unwrap();
    let found = check();
    assert!(!found.contains("none is there"), "{found}");
}
