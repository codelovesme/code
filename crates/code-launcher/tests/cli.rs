// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Exercise the layout actually shipped: code beside code-driver.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::RwLock;

/// A program started while another test is still writing an executable takes
/// that open file with it for a moment, and starting the executable then
/// fails with "Text file busy". So nothing starts while one is being written.
static EXECUTABLES: RwLock<()> = RwLock::new(());

fn start(cmd: &mut Command) -> Child {
    let _nothing_written = EXECUTABLES.read().unwrap_or_else(|e| e.into_inner());
    cmd.spawn().unwrap()
}

fn output(cmd: &mut Command) -> Output {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    start(cmd).wait_with_output().unwrap()
}

fn bundle(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-launcher-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let launcher = Path::new(env!("CARGO_BIN_EXE_code-launcher"));
    let backend = launcher
        .parent()
        .unwrap()
        .join(format!("code{}", std::env::consts::EXE_SUFFIX));
    let _nothing_started = EXECUTABLES.write().unwrap_or_else(|e| e.into_inner());
    fs::copy(
        launcher,
        dir.join(format!("code{}", std::env::consts::EXE_SUFFIX)),
    )
    .unwrap();
    fs::copy(
        backend,
        dir.join(format!("code-driver{}", std::env::consts::EXE_SUFFIX)),
    )
    .unwrap();
    dir
}

fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(dir.join(format!("code{}", std::env::consts::EXE_SUFFIX)));
    cmd.current_dir(dir)
        .env_remove("CODE_RUN")
        .env("CODE_CACHE_DIR", dir.join("cache"));
    cmd
}

fn run(dir: &Path, args: &[&str]) -> Output {
    output(command(dir).args(args))
}

#[test]
fn the_bundle_delegates_other_commands_and_checks_a_run() {
    let dir = bundle("commands");
    let version = run(&dir, &["--version"]);
    assert!(version.status.success());
    let said = String::from_utf8(version.stdout).unwrap();
    let release = format!("Code v{} (language ", env!("CARGO_PKG_VERSION"));
    assert!(
        said.starts_with(&release) && said.ends_with(")\n"),
        "{said}"
    );
    fs::write(
        dir.join("main.code"),
        "Grade { score ∈ Number } => return Ack\nsend Grdae { score = 88 } to this get r\nassert r ∈ Exception\n",
    )
    .unwrap();
    // The unchecked build is cached before the checked runs, which must not
    // start it.
    assert!(run(&dir, &["run", "--no-check"]).status.success());
    for _ in 0..2 {
        let refused = run(&dir, &["run"]);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("unknown-handler"));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_frontend_invalidates_a_changed_linked_file() {
    let dir = bundle("changed-source");
    fs::write(
        dir.join("main.code"),
        "link \"child.code\" as child\nsend Answer to child get r\nassert r.value = 1\n",
    )
    .unwrap();
    fs::write(
        dir.join("child.code"),
        "Answer {} => return R { value = 1 }\n",
    )
    .unwrap();
    assert!(run(&dir, &["run"]).status.success());
    assert!(run(&dir, &["run"]).status.success());
    fs::write(
        dir.join("child.code"),
        "Answer {} => return R { value = 2 }\n",
    )
    .unwrap();
    let stale = run(&dir, &["run"]);
    assert!(!stale.status.success(), "the old executable would pass");
    assert!(String::from_utf8_lossy(&stale.stderr).contains("assertion failed"));
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
fn cached(dir: &Path, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = fs::read_dir(dir.join("cache/run"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_none())
        .unwrap();
    let _nothing_started = EXECUTABLES.write().unwrap_or_else(|e| e.into_inner());
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn the_frontend_execs_with_the_same_process_streams_and_status() {
    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    let dir = bundle("process");
    fs::write(dir.join("main.code"), "assert true\n").unwrap();
    assert!(run(&dir, &["run"]).status.success());
    cached(&dir, "#!/bin/sh\nread -r value\nprintf '%s:%s:%s:%s\\n' \"$$\" \"$#\" \"$CODE_EXEC_TEST\" \"$value\"\nprintf 'stderr intact\\n' >&2\nexit 7\n");
    let mut child = start(
        command(&dir)
            .arg("run")
            .env("CODE_EXEC_TEST", "inherited")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let pid = child.id();
    child.stdin.take().unwrap().write_all(b"input\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("{pid}:0:inherited:input\n")
    );
    assert_eq!(out.stderr, b"stderr intact\n");
    cached(&dir, "#!/bin/sh\nkill -TERM $$\n");
    assert_eq!(run(&dir, &["run"]).status.signal(), Some(15));
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn failed_frontend_exec_falls_back_to_interpreting() {
    use std::os::unix::fs::PermissionsExt;
    let dir = bundle("exec-fails");
    fs::write(dir.join("main.code"), "assert true\n").unwrap();
    assert!(run(&dir, &["run"]).status.success());
    let exe = cached(&dir, "not executable\n");
    fs::set_permissions(exe, fs::Permissions::from_mode(0o644)).unwrap();
    let output = run(&dir, &["run"]);
    assert!(output.status.success());
    let note = String::from_utf8(output.stderr).unwrap();
    assert!(note.starts_with("note: could not start the built program ("));
    assert!(note.ends_with("); interpreting it\n"));
    fs::remove_dir_all(dir).unwrap();
}

/// Installed, `code` is reached through a link (cdlvsm's `~/.local/bin/code`)
/// in another directory. On macOS the program is told the link's path, not
/// its own, and 2.37.0 looked for code-driver beside the link.
#[cfg(unix)]
#[test]
fn a_linked_code_finds_its_driver_and_runs_warm() {
    let dir = bundle("linked");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(dir.join("code"), bin.join("code")).unwrap();
    fs::write(dir.join("main.code"), "assert 1 + 1 = 2\n").unwrap();
    for pass in ["cold", "warm"] {
        let out = output(
            Command::new(bin.join("code"))
                .arg("run")
                .current_dir(&dir)
                .env_remove("CODE_RUN")
                .env("CODE_CACHE_DIR", dir.join("cache")),
        );
        assert!(
            out.status.success(),
            "{pass}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let version = output(Command::new(bin.join("code")).arg("--version"));
    assert!(version.status.success());
    fs::remove_dir_all(dir).unwrap();
}
