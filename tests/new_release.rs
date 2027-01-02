// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A project whose modules were pinned with an older release of Code: the
//! error says which command helps, and the command does.
//!
//! The registry is a directory laid out as a release, reached through
//! `CODE_MODULE_RELEASE` and `file://`. Its one module, `math`, is a few
//! lines of C, so that it can say it is of any release.
#![cfg(all(feature = "install", target_os = "linux"))]
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const MODULE: &str = r#"
#include "code_abi.h"
unsigned int code_module_abi_version(void) { return ABI; }
void code_release(CodeValue *value) { (void)value; }
void code_module_dispatch(CodeValue *out, const CodeValue *particle) { *out = *particle; }
"#;

fn publish(root: &Path, version: &str, abi: &str) {
    let dir = root.join(format!("releases/download/v{version}"));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("math.c");
    fs::write(&source, MODULE).unwrap();
    let platform = code::module_install::current_platform();
    let asset = format!("math-{platform}.so");
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", &format!("-DABI={abi}"), "-I"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .arg(&source)
        .arg("-o")
        .arg(dir.join(&asset))
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let sha = code::module_install::sha256_of(&dir.join(&asset)).unwrap();
    fs::write(
        dir.join("math.json"),
        format!(
            r#"{{"name": "math", "version": "{version}", "abi_version": 2, "handlers": ["Seven"],
  "capabilities": {{"schema_version": 2, "handler_contracts": [{{"name": "Seven",
    "fields": [{{"wire_name": "value", "type": "Number"}}], "answers": [{{"name": "Seven",
    "fields": [{{"wire_name": "value", "type": "Number"}}]}}]}}]}},
  "platforms": {{"{platform}": {{"asset": "{asset}", "sha256": "{sha}"}}}}}}"#
        ),
    )
    .unwrap();
}

fn code(root: &Path, version: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .args(args)
        .current_dir(root.join("project"))
        .env("HOME", root)
        .env("NO_COLOR", "1")
        .env(
            "CODE_MODULE_RELEASE",
            format!("file://{}/releases/tag/v{version}", root.display()),
        )
        .output()
        .unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn the_error_names_the_command_and_the_command_helps() {
    let root = std::env::temp_dir().join(format!("code-new-release-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let project = root.join("project");
    fs::create_dir_all(project.join(".code")).unwrap();
    publish(&root, "1.0.0", "1");
    publish(&root, "2.0.0", "CODE_ABI_VERSION");
    fs::write(
        project.join("main.code"),
        "link \"math.so\" as math\nsend Seven { value = 7 } to math get seven\nassert seven.value = 7\n",
    )
    .unwrap();

    let out = code(&root, "1.0.0", &["install", "math"]);
    assert!(out.status.success(), "{}", text(&out));
    let mut modes: Vec<&[&str]> = vec![&["run", "--interpret", "main.code"]];
    if cfg!(feature = "llvm") {
        modes.push(&["run", "main.code"]);
    }
    for mode in &modes {
        let out = code(&root, "1.0.0", mode);
        let said = text(&out);
        assert!(!out.status.success(), "{mode:?}: {said}");
        assert!(
            said.contains("is of another release of Code") && said.contains("`code upgrade`"),
            "{mode:?}: {said}"
        );
    }

    let out = code(&root, "2.0.0", &["upgrade"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "installed math@2.0.0\n"
    );
    for mode in &modes {
        let out = code(&root, "2.0.0", mode);
        assert!(out.status.success(), "{mode:?}: {}", text(&out));
    }

    // A fresh clone has the lock and not the bytes.
    fs::remove_dir_all(project.join(".code/modules")).unwrap();
    let out = code(&root, "2.0.0", &["install"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "installed math@2.0.0\n"
    );
    let out = code(&root, "2.0.0", modes[0]);
    assert!(out.status.success(), "{}", text(&out));

    // Bytes that changed behind the lock's back are not taken quietly.
    let lock = project.join(".code/lock.json");
    let pinned = fs::read_to_string(&lock).unwrap();
    let sha = pinned.split("\"sha256\": \"").nth(1).unwrap()[..64].to_string();
    fs::write(&lock, pinned.replace(&sha, &"0".repeat(64))).unwrap();
    let out = code(&root, "2.0.0", &["install"]);
    assert!(!out.status.success());
    assert!(
        text(&out).contains("no longer has the bytes the lock names"),
        "{}",
        text(&out)
    );
    let kept = fs::read_to_string(&lock).unwrap();
    assert!(
        kept.contains(&"0".repeat(64)),
        "the lock was rewritten: {kept}"
    );
    fs::remove_dir_all(&root).unwrap();
}
