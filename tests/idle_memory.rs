// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A long-running program gives freed memory back when it has nothing to do
//! (`runtime.c`, `code_program_start` and `code_give_memory_back`).
//!
//! Read from the process itself, not from the runtime's own count of blocks:
//! nothing leaks here, and the count was right all the while a host held
//! 1.4 GB with 91 MB in use.

#![cfg(all(feature = "llvm", target_os = "linux", target_env = "gnu"))]

use std::process::Command;
use std::time::{Duration, Instant};
use std::{fs, thread};

/// What the process holds that no file backs, in MB.
fn own_memory_mb(pid: u32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).expect("read the status");
    let kb = status
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("a RssAnon line");
    kb.parse::<u64>().expect("a number") / 1024
}

/// What may stay: the free end of each arena but the main one, which nothing
/// can give back for a thread (3 of 64 MB), and the program itself.
const MOST_LEFT_MB: u64 = 3 * 64 + 24;

#[test]
fn an_idle_program_gives_freed_memory_back() {
    let dir = std::env::temp_dir().join(format!("code-idle-memory-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test directory");
    let repo = env!("CARGO_MANIFEST_DIR");
    // Unoptimised: a compiler may drop writes to memory that is freed next.
    let built = Command::new("cc")
        .args(["-O0", "-shared", "-fPIC", "-pthread", "-Isrc", "-o"])
        .arg(dir.join("freed.so"))
        .args(["tests/native_modules/test_freed_memory.c", "src/runtime.c"])
        .args(["-lm", "-ldl"])
        .current_dir(repo)
        .status()
        .expect("run cc");
    assert!(built.success(), "the module did not build");
    let source = dir.join("main.code");
    fs::write(
        &source,
        "link \"freed.so\" as freed\nsend Go {} to freed get went\nassert went ∈ Exception\n",
    )
    .expect("write the program");
    let program = dir.join("main");
    code::compile_file(&source, code::BuildTarget::Exe, &program, false).expect("build");

    let mut child = Command::new(&program)
        .current_dir(&dir)
        .env_remove("MALLOC_ARENA_MAX")
        .env_remove("GLIBC_TUNABLES")
        .spawn()
        .expect("start the program");
    // 24 threads, 30 MB each. Left to glibc, 720 MB stays for good. The look
    // comes every 5 s, and every 20 s for what was still in use at the last.
    let deadline = Instant::now() + Duration::from_secs(100);
    let mut most = 0;
    let mut now = 0;
    let mut low_since = None;
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
        assert!(child.try_wait().expect("ask").is_none(), "it ended early");
        now = own_memory_mb(child.id());
        most = most.max(now);
        if most > 600 && now < MOST_LEFT_MB {
            let since = *low_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(3) {
                break;
            }
        } else {
            low_since = None;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
    assert!(most > 600, "the module never used much: {most} MB");
    assert!(now < MOST_LEFT_MB, "{now} MB still held, of {most} MB");
}
