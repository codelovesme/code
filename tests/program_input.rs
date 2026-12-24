// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! What a program is given from outside: the words it was started with
//! (`env`'s `Args`) and its standard input (`console`'s `ReadLine` and
//! `ReadAll`). Every way a program runs must hand over the same — interpreted
//! inside `code`, built and started by `code run`, and started by itself with
//! its modules opened beside it (`.so`) or linked in (`.a`).

#![cfg(all(feature = "llvm", feature = "native-modules", target_os = "linux"))]

#[path = "support/modules.rs"]
mod modules;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn run(mut command: Command, dir: &Path, input: &[u8]) -> (bool, String) {
    let mut child = command
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the program");
    // A program that reads nothing may be gone before this is written.
    let _ = child.stdin.take().expect("its input").write_all(input);
    let out = child.wait_with_output().expect("wait for the program");
    let said =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), said)
}

/// `env` and `console` as `.so` and as `.a`, the archive built the way a
/// release builds it; once for the whole file.
fn built_modules() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("code-input-modules-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create modules directory");
        let platform = code::module_install::current_platform();
        for module in ["env", "console"] {
            fs::copy(modules::build_so(module), dir.join(format!("{module}.so")))
                .expect("copy .so");
            let out = modules::script("build-module-static.sh")
                .arg(module)
                .arg(&dir)
                .output()
                .expect("run build-module-static.sh");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            for end in ["a", "a.libs"] {
                fs::rename(
                    dir.join(format!("{module}-{platform}.{end}")),
                    dir.join(format!("{module}.{end}")),
                )
                .expect("name the archive");
            }
        }
        dir
    })
}

/// `program` says `{ext}` where a module's extension goes.
fn every_way(tag: &str, program: &str, words: &[&str], input: &[u8], expected: &str) {
    let dir = std::env::temp_dir().join(format!("code-input-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    for file in fs::read_dir(built_modules()).expect("the built modules") {
        let file = file.expect("a built module").path();
        fs::copy(&file, dir.join(file.file_name().expect("its name"))).expect("copy a module");
    }
    for ext in ["so", "a"] {
        let source = dir.join(format!("{ext}.code"));
        fs::write(&source, program.replace("{ext}", ext)).expect("write program");
        let code = || Command::new(env!("CARGO_BIN_EXE_code"));
        let mut ways = Vec::new();
        // An archive is for `code build` alone.
        if ext == "so" {
            let mut interpreted = code();
            interpreted.args(["run", "--interpret"]).arg(&source);
            interpreted.arg("--").args(words);
            ways.push(("interpreted", interpreted));
            let mut started = code();
            started.arg("run").arg(&source).arg("--").args(words);
            ways.push(("code run", started));
        }
        let exe = dir.join(format!("{ext}-program"));
        let built = code()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .output();
        let built = built.expect("spawn code build");
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let mut alone = Command::new(&exe);
        alone.args(words);
        ways.push(("built", alone));
        for (way, command) in ways {
            let (ok, said) = run(command, &dir, input);
            assert!(ok, "{tag} {way} .{ext}: {said}");
            assert_eq!(said, expected, "{tag} {way} .{ext}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_program_reads_its_words() {
    let program = "link \"env.{ext}\" as env\nlink \"console.{ext}\" as term\n\
                   emit Args {} to env get args\nemit Print { value = \"$args.value\" } to term\n";
    every_way("none", program, &[], b"", "[]\n");
    // `--help` and `--no-check` after `--` are the program's, not `code`'s.
    every_way(
        "words",
        program,
        &["ada", "--help", "--no-check", "two words", "é", "--"],
        b"",
        "[\"ada\",\"--help\",\"--no-check\",\"two words\",\"é\",\"--\"]\n",
    );
}

#[test]
fn a_program_reads_its_input_line_by_line() {
    let program = "link \"console.{ext}\" as term\n\
                   loop\n    emit ReadLine {} to term get line\n    \
                   if not line.found, break\n    \
                   emit Print { value = \"[$line.value]\" } to term\n";
    every_way(
        "lines",
        program,
        &[],
        "one\r\n\ntwo é".as_bytes(),
        "[one]\n[]\n[two é]\n",
    );
    every_way("no-lines", program, &[], b"", "");
}

#[test]
fn a_program_reads_all_its_input() {
    let program = "link \"console.{ext}\" as term\n\
                   emit ReadLine {} to term get first\nemit ReadAll {} to term get rest\n\
                   if rest is Exception\n    emit Print { value = rest.message } to term\n\
                   if rest is not Exception\n    \
                   emit Print { value = \"$first.value|$rest.value\" } to term\n";
    every_way("all", program, &[], b"head\nb\nc", "head|b\nc\n");
    every_way(
        "not-text",
        program,
        &[],
        b"head\n\xff\xfe",
        "standard input is not text (UTF-8)\n",
    );
}
