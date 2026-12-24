// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Seconds of CPU (user + system) a process has used so far, for the tests
//! that a server idles rather than spins.
//!
//! Pulled in with `#[path = "support/cpu.rs"] mod cpu;`.

use std::fs;

/// From `/proc/<pid>/stat` on Linux, whose second field is the executable
/// name in parentheses and may itself contain spaces — so the fields are
/// counted from after the last `)`, where the state (field 3) begins, making
/// utime (14) and stime (15) the twelfth and thirteenth from there. Elsewhere
/// the system's own tool.
pub fn cpu_seconds(pid: u32) -> f64 {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return tool_cpu_seconds(pid);
    };
    let tail = &stat[stat.rfind(')').expect("the comm field is parenthesised") + 1..];
    let fields: Vec<&str> = tail.split_whitespace().collect();
    let ticks = |i: usize| fields[i].parse::<f64>().expect("a clock-tick count");
    // USER_HZ is 100 on every Linux this runs on, and the assertions using
    // this have enough margin that being wrong about it would not change
    // the verdict.
    (ticks(11) + ticks(12)) / 100.0
}

/// macOS: `ps -o time=`, which prints `[[dd-]hh:]mm:ss.ss` of user + system
/// time.
#[cfg(not(windows))]
fn tool_cpu_seconds(pid: u32) -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    let (days, clock) = match text.split_once('-') {
        Some((d, rest)) => (d.parse::<f64>().expect("days"), rest),
        None => (0.0, text),
    };
    days * 86_400.0
        + clock
            .split(':')
            .map(|part| part.parse::<f64>().expect("a time field"))
            .fold(0.0, |total, part| total * 60.0 + part)
}

/// Windows: the process's `TotalProcessorTime`, from PowerShell.
#[cfg(windows)]
fn tool_cpu_seconds(pid: u32) -> f64 {
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "(Get-Process -Id {pid}).TotalProcessorTime.TotalSeconds.ToString([cultureinfo]::InvariantCulture)"
            ),
        ])
        .output()
        .expect("run powershell");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("seconds of CPU")
}
