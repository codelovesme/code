// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// `Path` is needed by `run` too now that it resolves modules; only `build`'s
// output path is LLVM-gated.
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[cfg(feature = "llvm")]
use code::codegen::BuildTarget;

/// Printed by `--version` / `-v`. The release workflow rewrites the package
/// version from the git tag before building (release.yml), so a tagged build
/// reports the release version here.
const VERSION: &str = concat!("Code v", env!("CARGO_PKG_VERSION"));

/// `run` builds and caches, falling back to interpreting; `build` compiles
/// through LLVM and links via `cc`. Both are meant to run every
/// language feature identically (see memory `new-language-rewrite`).
/// `code test | head` closes our output while we are still writing it, and
/// `println!` panics on that. It is no fault of ours or the program's, so
/// the command ends there without a word. `SIGPIPE` keeps its setting: a
/// program run by this process must not die of a socket somebody closed.
fn quiet_when_nobody_reads() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let said = info.payload().downcast_ref::<String>();
        // The reader is gone: 32 on Unix, 232 and 109 on Windows. A full disk
        // is still said.
        let gone = ["(os error 32)", "(os error 232)", "(os error 109)"];
        if said.is_some_and(|s| {
            s.starts_with("failed printing to std") && gone.iter().any(|g| s.ends_with(g))
        }) {
            std::process::exit(1);
        }
        usual(info);
    }));
}

fn main() -> ExitCode {
    quiet_when_nobody_reads();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let command = argv.first().cloned().unwrap_or_default();
    let rest: Vec<String> = argv.into_iter().skip(1).collect();
    // `-h`/`--help` anywhere after the command asks about *that* command, so
    // it is answered before the command's own arguments are parsed — a help
    // flag should never have to be in the right position, and asking for help
    // is never an error (stdout, exit 0). After `--` it is the program's.
    let ours = rest.iter().take_while(|a| *a != "--");
    if ours.into_iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", help_for(&command));
        return ExitCode::SUCCESS;
    }
    let mut args = rest.into_iter();
    match command.as_str() {
        // What `code run` starts in the background to build a large program
        // optimised for its next run. Not a command for people.
        #[cfg(feature = "llvm")]
        "--build-optimised-run" => {
            if let Some(path) = args.next() {
                let checked = args.next().as_deref() != Some("--no-check");
                code::build_optimised_run(Path::new(&path), checked);
            }
            ExitCode::SUCCESS
        }
        "run" => {
            // No path means the directory you are standing in, which is a
            // project — the same default `build` takes.
            let mut path = None;
            let mut checked = true;
            let mut interpret = std::env::var("CODE_RUN").is_ok_and(|v| v == "interpret");
            // What follows `--` is the program's own, unread here.
            for arg in args.by_ref() {
                match arg.as_str() {
                    "--" => break,
                    "--no-check" => checked = false,
                    "--strict" => {
                        eprintln!("{STRICT_IS_GONE}");
                        return ExitCode::FAILURE;
                    }
                    "--interpret" => interpret = true,
                    unknown if unknown.starts_with('-') => {
                        eprintln!("error: unknown argument '{unknown}'");
                        return ExitCode::FAILURE;
                    }
                    _ if path.is_some() => {
                        eprintln!("error: code run takes one path, not '{arg}'");
                        return ExitCode::FAILURE;
                    }
                    _ => path = Some(arg),
                }
            }
            let words: Vec<String> = args.collect();
            let path = path.unwrap_or_else(|| ".".to_string());
            match entry_point(&path) {
                Ok(entry) => {
                    if interpret {
                        run_interpreted(&entry, checked, &words)
                    } else {
                        run_built(&entry, checked, &words)
                    }
                }
                Err(message) => {
                    eprintln!("error: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        #[cfg(feature = "llvm")]
        "build" => {
            // The path is optional and defaults to `.`, like `run`'s, and
            // may stand anywhere among the flags, as `run`'s does: anything
            // that is not a flag or a flag's value is it.
            let mut args = args.peekable();
            let mut path: Option<String> = None;
            let mut out: Option<PathBuf> = None;
            let mut target = BuildTarget::Exe;
            let mut release = false;
            let mut checked = true;
            let mut timings = false;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    // `--output` too: the long form is what a reader
                    // expects beside `--target` and `--release`.
                    "-o" | "--output" => out = args.next().map(PathBuf::from),
                    "-r" | "--release" => release = true,
                    "--no-check" => checked = false,
                    "--strict" => {
                        eprintln!("{STRICT_IS_GONE}");
                        return ExitCode::FAILURE;
                    }
                    "--timings" => timings = true,
                    // How a module named by identity (`link "math"`) is
                    // linked: into the program, or opened beside it.
                    // The loader reads it as `CODE_LINK`.
                    "--link" => match args.next().as_deref() {
                        Some(value @ ("static" | "dynamic")) => {
                            std::env::set_var("CODE_LINK", value)
                        }
                        _ => {
                            eprintln!("error: --link takes static or dynamic");
                            return ExitCode::FAILURE;
                        }
                    },
                    "-t" | "--target" => {
                        let Some(value) = args.next() else {
                            eprintln!("error: --target takes a value (exe|shared|static|wasm)");
                            return ExitCode::FAILURE;
                        };
                        match BuildTarget::parse(&value) {
                            Some(t) => target = t,
                            None => {
                                eprintln!(
                                    "error: unknown target '{value}' (expected exe|shared|static|wasm)"
                                );
                                return ExitCode::FAILURE;
                            }
                        }
                    }
                    unknown if unknown.starts_with('-') => {
                        eprintln!("error: unknown argument '{unknown}'");
                        return ExitCode::FAILURE;
                    }
                    _ if path.is_some() => {
                        eprintln!("error: code build takes one path, not '{arg}'");
                        return ExitCode::FAILURE;
                    }
                    _ => path = Some(arg),
                }
            }
            let path = path.unwrap_or_else(|| ".".to_string());
            code::timings::enable(timings);
            let started = std::time::Instant::now();
            let entry = match entry_point(&path) {
                Ok(entry) => entry,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            };
            let out = out.unwrap_or_else(|| default_output_path(&path, target));
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        eprintln!("error: cannot create '{}': {e}", parent.display());
                        return ExitCode::FAILURE;
                    }
                }
            }
            let status = build_file(&entry, target, &out, release, checked);
            if let Some(report) = code::timings::report(started.elapsed()) {
                eprint!("{report}");
            }
            status
        }
        "init" => cmd_init(args.collect()),
        "cache" => cmd_cache(args.collect()),
        #[cfg(feature = "install")]
        "install" => cmd_install(args.collect()),
        #[cfg(feature = "install")]
        "upgrade" => cmd_upgrade(args.collect()),
        #[cfg(feature = "install")]
        "uninstall" => cmd_uninstall(args.collect()),
        #[cfg(feature = "install")]
        "list" => cmd_list(),
        "check" => cmd_check(args.collect()),
        "trace" => cmd_trace(args.collect()),
        "replay" => cmd_replay(args.collect()),
        "test" => cmd_test(args.collect()),
        "handlers" => cmd_handlers(args.collect()),
        "doc" => cmd_doc(args.collect()),
        #[cfg(feature = "repl")]
        "repl" => match args.next() {
            Some(unknown) => {
                eprintln!("error: code repl takes no arguments, not '{unknown}'\n\n{REPL_HELP}");
                ExitCode::FAILURE
            }
            None => {
                code::repl::run();
                ExitCode::SUCCESS
            }
        },
        "format" => cmd_format(args.collect()),
        // Global flags rather than subcommands, so they take no feature gate
        // and work even in the wasm-only interpreter build.
        "--version" | "-v" | "version" => {
            println!("{VERSION} (language {})", code::LANGUAGE_VERSION);
            ExitCode::SUCCESS
        }
        "--help" | "-h" | "help" => {
            // `code help build` answers about `build`, like `git help`.
            println!("{}", help_for(args.next().unwrap_or_default().as_str()));
            ExitCode::SUCCESS
        }
        "" => {
            // No command at all is a usage error, not a request for help —
            // but printing the help is still the most useful thing to say.
            eprintln!("{HELP}");
            ExitCode::FAILURE
        }
        other => {
            eprintln!("error: unknown command '{other}' — run `code --help`");
            ExitCode::FAILURE
        }
    }
}

/// The help text for one command, or the whole tool when the command is not
/// one that has its own. Kept beside `main`'s dispatch so a command that
/// gains a flag and a command that gains a line of help are the same edit.
fn help_for(command: &str) -> &'static str {
    match command {
        "run" => "usage: code run [path] [--no-check] [--interpret] [-- argument...]\n\nRuns a file, or a project's main.code. Defaults to `.`. `link` \
resolves relative to the file doing the linking. The program is built first and
the build kept in the shared cache (`code cache`), so running it again starts
at once; where it cannot be built (no LLVM, no linker) it is interpreted.
--interpret (or CODE_RUN=interpret) always interprets. An error `code check` can
prove is refused before the program runs; --no-check runs it anyway. A failure
nobody takes goes to the program's `Exception { message ∈ String, … } =>`, or is
lost; with CODE_TEST=1 it is printed and the status is not zero. What follows `--` is given
to the program, which reads it with the `env` module's `Args`.",
        "build" => BUILD_HELP,
        "install" | "upgrade" | "uninstall" | "list" | "module" => MODULE_HELP,
        // Reachable as `code help init` too: someone who knows the command
        // exists but not where it lives should still find it.
        "init" => INIT_HELP,
        "check" => CHECK_HELP,
        "trace" => TRACE_HELP,
        "replay" => REPLAY_HELP,
        "handlers" => HANDLERS_HELP,
        "doc" => DOC_HELP,
        "repl" => REPL_HELP,
        "format" => FORMAT_HELP,
        "test" => TEST_HELP,
        "cache" => CACHE_HELP,
        _ => HELP,
    }
}

const HELP: &str = "\
code — the Code programming language

usage:
  code <command> [arguments]

commands:
  init [name]                    scaffold a project here, or in <name>
  run [path]                     run a file, or a project's main.code (built once, then cached)
  build [path] [options]         compile one, into a build/ beside it
  install <name-or-url>          fetch a module into ./.code/modules
                                 (--platform wasm32 for a browser build)
  upgrade                        bring the project's modules to this release
  uninstall <name>               delete it, and its lock entry
  list                           what is installed, and what is available
  check [path]                   report static handler diagnostics as JSON
  trace [path] [options]         record particle boundaries as JSON
  replay <trace> [path]          replay a trace against a program
  test [path]...                 run the fixtures in tests/, or the ones named
  handlers [path]                describe source handlers as JSON
  doc [path] [-o <file>]         the same, as a page to read
  repl                           run what you type, line by line
  format [--check] <path>...     the canonical layout, rewritten in place
  cache [clean]                  where the build cache is and how big; empty it

  -h, --help [command]           this, or one command's own help
  -v, --version                  which build this is

`run` and `build` take either a file or a directory, and default to `.`. A
directory means its main.code. Artifacts always go in a build/ beside what
you named.";

const CACHE_HELP: &str = "\
usage: code cache [clean]

`code build` keeps what it compiled — the C runtime, and each part of a
large program's machine code — in one cache shared by every project, keyed
by content, so an unchanged part is not compiled twice. With no argument,
says where the cache is and how big it is; `clean` empties it.

  CODE_CACHE_DIR     where it is (default $XDG_CACHE_HOME/code, ~/.cache/code)
  CODE_CACHE_LIMIT   bytes it may hold before the least used go (default 1 GB)
  CODE_CACHE=0       build without it";

/// `code cache [clean]`.
fn cmd_cache(args: Vec<String>) -> ExitCode {
    match args.first().map(String::as_str) {
        None => {
            let Some(dir) = code::cache::dir() else {
                println!("the build cache is off (CODE_CACHE=0, or no home directory)");
                return ExitCode::SUCCESS;
            };
            let (bytes, entries) = code::cache::size();
            println!(
                "{}: {entries} entries, {:.1} MB",
                dir.display(),
                bytes as f64 / 1_000_000.0
            );
            ExitCode::SUCCESS
        }
        Some("clean") if args.len() == 1 => match code::cache::clean() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: cannot empty the build cache: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("{CACHE_HELP}");
            ExitCode::FAILURE
        }
    }
}

const BUILD_HELP: &str = "\
usage: code build [path] [options]

Compiles a file, or a project's main.code. Defaults to `.`. Without -o the
artifact goes in a build/ directory beside what you named, called after it:

  code build              -> build/<this directory>
  code build demo         -> demo/build/demo
  code build x.code       -> build/x
  code build src/x.code   -> src/build/x

options:
  -t, --target exe|shared|static|wasm   default exe
  -r, --release                         -O2; the default is unoptimized
      --link static|dynamic             how `link \"<name>\"` modules are linked:
                                        into the program (an executable's
                                        default) or opened beside it (a
                                        shared library's); also CODE_LINK
      --no-check                        build it even with an error `code check`
                                        can prove; without this it is refused
      --timings                         say where the build's time went
                                        (also CODE_TIMINGS=1)
  -o, --output <path>                   where to write it";

const MODULE_HELP: &str = "\
usage: code install <name-or-url> [--global] [--platform <platform>]
       code install
       code upgrade
       code uninstall <name>
       code list

A first-party module installs by name, from this binary's own release — one
tag carries the CLI and every module at one version. A community module, one
somebody else publishes, installs by the name it has in the community index,
and any module by the URL of its manifest. Bytes land in ./.code/modules and
are pinned by sha256 in ./.code/lock.json — `--global` puts them in
~/.code/modules and records the same lock entry.

Without a name, `install` fetches every module the lock names, as it names
them: what a fresh clone of a project needs. `upgrade` brings them to the
release this `code` is of, which is what they need after a new one, and
community modules to the version the index has.

`--platform` names the target the module is for, defaulting to this machine.
`--platform wasm32` fetches the archive a browser build links in, which is
what an application built with `--target wasm` needs: it does not run where
it was built, so there is no host to detect.";

const INIT_HELP: &str = "\
usage: code init [name]

Scaffolds a project in the current directory, or in <name>. Writes main.code
(which runs as written, with nothing installed), an empty .code/lock.json —
.code/ is what marks the project root — and a .gitignore. An existing file is
a refusal, never a merge.";

const TEST_HELP: &str = "\
usage: code test [path]...

Runs each fixture twice, interpreted and built, and reports it. A fixture
passes by running to the end both ways; one whose file name starts with
`fail_` passes by *not* doing so, both ways. There is nothing else to declare
— `assert` is already the language's way of saying what should hold.

The built run has CODE_CHECK_LEAKS on: it also fails if the program ends
still owning memory, or if its memory was not reused (a leak that would grow
a long-running program).

No path means ./tests, walked for *.code. A path may be a directory or a
single fixture. Exits non-zero if any fixture did not do what its name says.";

const FORMAT_HELP: &str = "\
usage: code format [--check] <path>...

Rewrites .code files in the one canonical layout. A path may be a directory,
walked for *.code. --check writes nothing and exits non-zero if anything
would change. A file that does not parse is an error, except a `fail_*.code`
fixture, which may be broken on purpose: it is reported and skipped.";

const HANDLERS_HELP: &str = "\
usage: code handlers [path]

Prints a deterministic JSON description of source handlers and linked modules
in a file or project. Defaults to `.`. Source handler contracts come from the
source declarations. Native handler names, effects, configuration, timeouts,
and contracts are included only when explicit module metadata provides them.";

const REPL_HELP: &str = "\
usage: code repl

Runs what you type, line by line. A name keeps its value for the lines after
it, a value on its own is shown, and an error leaves the session as it was.

  > x = 20
  > x + 1
  21

A line that ends in `=>`, and an `if` or a `loop`, waits for its body; an empty
line ends that. Handlers, types and `link` work as in a file of the directory
you are in, and a handler given again takes the place of the first. It always
interprets. `exit` or ctrl-D leaves.";

const DOC_HELP: &str = "\
usage: code doc [path] [-o <file>] [--fragment]

Writes a page that lists every handler of a file or project, and of each
.code module it links: the fields it takes with their types, what it answers,
and the comment above it. `path` defaults to `.`; the page to doc.html.

A module's module.json does as well as a project, for the module's own page.

  -o <file>      where to write it; `-` prints it
  --fragment     only what goes inside a page, for one that has its own look";

const CHECK_HELP: &str = "\
usage: code check [path] [--write-types [--observed <file>]]

Reports statically detectable local handler-call diagnostics as JSON. Defaults
to `.`. Runtime dispatch remains permissive; a non-zero exit means the report
contains an error.

Every field of a handler has a label. --write-types writes the ones that are
missing, in the project's own files only: what the program shows (what is sent
to the handler, to the last field), and `Any` where nothing in it says, with a
list of those.
It also adds `∪ Null` to a label some value leaves out or gives null, and `…`
to a handler that is sent more than it names.
--observed adds what the fixtures saw arrive: run them first with
CODE_OBSERVE=<file> set (`code test`).";

const TRACE_HELP: &str = "\
usage: code trace [path] [--compiled] [-o <file>]

Runs a file, or a project's main.code, and records every `send` and `emit`,
with what it was answered, as deterministic JSON. Defaults to `.`. With -o/--output the trace is written to
a file; otherwise it is printed to stdout.

--compiled builds and runs an instrumented native executable instead of
interpreting it, and needs LLVM and a native C toolchain. Both modes record
the same in the same schema.

Tracing is opt-in and does not change ordinary runtime dispatch. Program I/O
still uses its usual streams, so prefer -o when the program writes to stdout.
A fatal execution error publishes no trace. Wasm, shared and static targets,
and inbound/host-asked boundaries, are not traced.";

const REPLAY_HELP: &str = "\
usage: code replay <trace> [path]

Reads a trace produced by `code trace` and re-asks its replayable top-level
particles against the real program. Defaults to `.` for the program path.
Nested and external boundaries are reported as skipped. Exits non-zero when a
replayed answer differs from the recorded answer.";

/// The directory `path` names, when it names one. A project is a directory
/// with a `main.code` in it; anything else is a file, or a mistake the caller
/// hears about from `entry_point`.
fn project_dir(path: &str) -> Option<PathBuf> {
    let path = PathBuf::from(path);
    path.is_dir().then_some(path)
}

/// The `.code` file `path` means: itself when it is a file, and its
/// `main.code` when it is a directory.
///
/// One command rather than two, decided by the argument — `code run x.code`
/// and `code run .` are the same question about different things, and a
/// second command spelling would only make the caller say which kind of path
/// they had just typed. What *is* decided by the kind is where `build` puts
/// the artifact: beside a file, in `build/` for a project.
fn entry_point(path: &str) -> Result<String, String> {
    match project_dir(path) {
        Some(dir) => {
            let entry = dir.join(PROJECT_ENTRY);
            if entry.is_file() {
                Ok(entry.to_string_lossy().into_owned())
            } else {
                Err(format!(
                    "no {PROJECT_ENTRY} in '{}' — a project's entry point is {PROJECT_ENTRY} (see code init)",
                    dir.display()
                ))
            }
        }
        None if Path::new(path).is_file() => Ok(path.to_string()),
        None => Err(format!("no such file or directory: '{path}'")),
    }
}

/// A project's entry point — the file `code init` writes, and the one thing
/// `run`/`build` assume about a directory.
const PROJECT_ENTRY: &str = "main.code";
/// Where a project's artifacts go: one directory, deletable in one go.
#[cfg(feature = "llvm")]
const BUILD_DIR: &str = "build";

/// What a directory is called, for naming its artifact. `.` and `..` have no
/// name of their own, so ask the filesystem which directory they actually
/// are.
fn directory_name(dir: &Path) -> String {
    code::paths::canonical(dir)
        .ok()
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "app".to_string())
}

/// `code init [name]` — a project that runs before anything is installed.
///
/// Three files, and the reasoning for each is that a fourth would be
/// decoration:
///
/// - `main.code`, which **runs as written**. The obvious template prints
///   something, and printing needs the `console` module, which is not
///   installed yet — so the first thing a new project would do is fail. This
///   one uses only the language and a core handler, and the next-steps text
///   says how to get printing.
/// - `.code/lock.json`, empty. Not ceremony: `.code/` is what marks the
///   project root, and `link` resolves an installed module by walking up to
///   the nearest one (`loader::find_project_code_dir`). Creating it is what
///   makes `code install` put modules *here* rather than in some ancestor
///   that happens to have a `.code/` of its own.
/// - `.gitignore`, one line. The lockfile is committed and the downloaded
///   binaries are not, which is the same split every lockfile ecosystem
///   makes and is easier to state now than to explain later.
///
/// Nothing is ever overwritten: an existing file is a refusal, not a merge.
fn cmd_init(args: Vec<String>) -> ExitCode {
    if let Some(unknown) = args.iter().find(|a| a.starts_with('-')) {
        eprintln!("error: code init takes a directory name, not '{unknown}'");
        return ExitCode::FAILURE;
    }
    // No name means "here", which is what a directory you have already made
    // and `cd`ed into wants.
    let root = match args.first() {
        Some(name) => Path::new(name).to_path_buf(),
        None => Path::new(".").to_path_buf(),
    };

    let files = [
        (root.join("main.code"), MAIN_TEMPLATE),
        (root.join(".code").join("lock.json"), LOCKFILE_TEMPLATE),
        (root.join(".gitignore"), GITIGNORE_TEMPLATE),
    ];
    // Checked before anything is written, so a refusal leaves the directory
    // exactly as it was rather than half-initialized.
    for (path, _) in &files {
        if path.exists() {
            eprintln!(
                "error: '{}' already exists — leaving it alone",
                path.display()
            );
            return ExitCode::FAILURE;
        }
    }
    for (path, contents) in &files {
        if let Some(parent) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                eprintln!("error: cannot create '{}': {e}", parent.display());
                return ExitCode::FAILURE;
            }
        }
        if let Err(e) = std::fs::write(path, contents) {
            eprintln!("error: cannot write '{}': {e}", path.display());
            return ExitCode::FAILURE;
        }
        println!("created {}", path.display());
    }

    let where_to = match args.first() {
        Some(name) => format!("cd {name} && "),
        None => String::new(),
    };
    println!();
    println!("  {where_to}code run");
    println!();
    println!("Printing lives in a module rather than the language:");
    println!("  code install console");
    println!("  then: link \"console\" as term");
    println!("        send Print {{ value = \"hello\" }} to term");
    ExitCode::SUCCESS
}

/// Every construct here is one a reader will need on their first day, and
/// nothing here needs a module — see `cmd_init`.
const MAIN_TEMPLATE: &str = r#"| A new Code program. `code run main.code` runs this as written.
|
| There is no print statement: writing output is a module's job, not
| the language's. `code install console` gets you one.

name = "world"
scores = [88, 94, 71]

| `send` sends a particle to a recipient. `core` is compiled in, so this
| works with nothing installed.
send Linked to core get where
assert where.value = false

| The only loop form there is. What survives it is an ordinary binding
| declared before it — a loop has no accumulator clause of its own.
| A block is the indented run under its header, `{ }` means an object, and
| `name = value` both assigns and declares; there is no `let`. To count from
| one number to another, loop over the list `Range` of the `arrays` module
| makes.
best = 0
loop score over scores
    if score > best
        best = score
assert best = 94

| Handlers are how a program answers its own particles. There are no
| functions.
Greet { who ∈ String } =>
    return Greeting { text = "hello, $who" }

send Greet { who = name } to this get greeting
assert greeting.text = "hello, world"
"#;

const LOCKFILE_TEMPLATE: &str = "{\n  \"modules\": {}\n}\n";

const GITIGNORE_TEMPLATE: &str = "\
# Installed module binaries. The lockfile beside them pins what they are,
# so a checkout can reproduce them with `code install`.
.code/modules/

# Where `code build <directory>` puts artifacts.
build/
";

/// A project's fixtures live here, and `code test` with no path means this.
const TESTS_DIR: &str = "tests";

/// `code test [path]...` — run every fixture and say which of them did what
/// its name says it would.
///
/// The convention is the one this repository's own suite already runs on: a
/// fixture must reach its end, and a `fail_*.code` fixture must not. That is
/// the whole contract, and it is deliberately not a framework — the language
/// has `assert`, so a test is just a program, and a runner only has to say
/// which programs stopped.
///
/// It lives here rather than in a wrapper because nothing about it is
/// specific to any framework built on Code: walking `tests/`, interpreting a
/// file, and reading the `fail_` prefix are all things `code` already knows
/// how to do, and every project that has fixtures wants the same answer.
///
/// **Both ways: interpreted, and built with `CODE_CHECK_LEAKS`.** Fixtures
/// assert what an application computes; running them through both output
/// modes also catches what the language promises and an application relies
/// on — the two modes agreeing, and a built program not leaking — before it
/// ships (see `run_fixture_compiled`).
fn cmd_test(args: Vec<String>) -> ExitCode {
    if let Some(unknown) = args.iter().find(|a| a.starts_with('-')) {
        eprintln!("error: code test takes paths, not '{unknown}'");
        return ExitCode::FAILURE;
    }

    let mut files = Vec::new();
    if args.is_empty() {
        let default_dir = Path::new(TESTS_DIR);
        if !default_dir.is_dir() {
            eprintln!(
                "no {TESTS_DIR}/ directory here — name the fixtures instead: code test <path>..."
            );
            return ExitCode::FAILURE;
        }
        collect_code_files(default_dir, &mut files);
    } else {
        for path in &args {
            collect_code_files(Path::new(path), &mut files);
        }
    }
    files.sort();

    if files.is_empty() {
        println!("no *.code fixtures found");
        return ExitCode::SUCCESS;
    }

    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("error: cannot find this binary to run fixtures with: {e}");
            return ExitCode::FAILURE;
        }
    };

    // Where each fixture's compiled build goes: this run's own directory,
    // removed at the end, so nothing is left beside the user's files.
    let scratch = std::env::temp_dir().join(format!("code-test-{}", std::process::id()));

    let mut passed = 0usize;
    let mut failed = 0usize;
    for (n, file) in files.iter().enumerate() {
        let must_fail = file
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("fail_"));
        let output = scratch.join(format!("fixture-{n}"));
        let modes = [
            ("interpreted", run_fixture(&exe, file)),
            ("compiled", run_fixture_compiled(&exe, file, &output)),
        ];

        if modes
            .iter()
            .all(|(_, outcome)| outcome.is_ok() != must_fail)
        {
            println!("ok    {}", file.display());
            passed += 1;
            continue;
        }

        println!("FAIL  {}", file.display());
        for (mode, outcome) in &modes {
            if outcome.is_ok() != must_fail {
                continue;
            }
            println!("      {mode}:");
            match outcome {
                // Indented whole: an error carries its source excerpt over
                // several lines, and only indenting the first would break
                // the caret's alignment with the line above it.
                Err(e) => e.lines().for_each(|line| println!("        {line}")),
                Ok(()) => println!("        ran to the end, but `fail_` says it should not have"),
            }
        }
        failed += 1;
    }
    let _ = std::fs::remove_dir_all(&scratch);

    println!();
    println!("{passed} passed, {failed} failed");
    if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Interpret one fixture, in a child process, and say whether it finished.
///
/// A child rather than a call straight into the interpreter, for the same
/// reason `tests/run_language_tests.rs` shells out: a fixture may `link` a
/// native module, and a module that dies takes its whole host process down
/// with it. Run in-process, one
/// bad module would kill the run and take the report of every other fixture
/// with it. In a child it is an exit code like any other failure — the
/// fixture is marked FAIL and the rest still run, which is the one thing a
/// test runner has to get right.
///
/// The fixture's own output is captured, so a passing run is silent and a
/// failing one shows what it said, verbatim: that text is the diagnostic,
/// and re-wording it here would only hide it.
fn run_fixture(exe: &Path, file: &Path) -> Result<(), String> {
    // `--interpret`, explicitly: a plain `code run` compiles (and caches)
    // by default, which would make this a second compiled run under the
    // "interpreted" label and leave the interpreter untested.
    let out = std::process::Command::new(exe)
        .arg("run")
        .arg("--interpret")
        .arg(file)
        .env_remove("CODE_RUN")
        .env("CODE_TEST", "1")
        .output()
        .map_err(|e| format!("cannot run '{}': {e}", exe.display()))?;
    if out.status.success() {
        return Ok(());
    }
    Err(said(&out))
}

/// Build one fixture as a program and run it with `CODE_CHECK_LEAKS` on.
///
/// The interpreter is not what ships: a built program runs on the compiled
/// runtime (`runtime.c`), with its own memory management, and that is where
/// a leak lives. Under `CODE_CHECK_LEAKS` a built program fails at exit if
/// it still owns a value, or if its memory was not reused the way it should
/// have been (2.38.0's lost frees, which passed every interpreted test while
/// a server grew ~120 MB/h). So every fixture runs both ways, and passes
/// only when both do what its name says.
fn run_fixture_compiled(exe: &Path, file: &Path, output: &Path) -> Result<(), String> {
    let built = std::process::Command::new(exe)
        .arg("build")
        .arg(file)
        .arg("-o")
        .arg(output)
        .output()
        .map_err(|e| format!("cannot run '{}': {e}", exe.display()))?;
    if !built.status.success() {
        return Err(said(&built));
    }
    let ran = std::process::Command::new(output)
        .env("CODE_CHECK_LEAKS", "1")
        .env("CODE_TEST", "1")
        .output()
        .map_err(|e| format!("cannot run '{}': {e}", output.display()))?;
    if ran.status.success() {
        return Ok(());
    }
    Err(said(&ran))
}

/// What a failed child said: its stderr, else its stdout, else its status
/// (a child killed by a signal usually says nothing at all).
fn said(out: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let said = if stderr.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        stderr.into_owned()
    };
    if said.trim().is_empty() {
        format!("no output ({})", out.status)
    } else {
        said.trim_end().to_string()
    }
}

/// Adds `∪ Null` round by round (`code::loosen`): a check stops at the first
/// thing wrong with each value, so one round shows the next what to add.
fn loosen(
    entry: &str,
    project: &std::path::Path,
    observed: &std::collections::HashMap<(String, String), code::ast::Label>,
) -> Result<usize, String> {
    let mut total = 0;
    for _ in 0..100 {
        let resolver = code::loader::PolicyResolver(code::loader::LinkPolicy::Any);
        let program = code::loader::load(entry, &resolver)?;
        let written = code::loosen::loosen(&program, project, observed)?;
        let added: usize = written.values().sum();
        if added == 0 {
            break;
        }
        total += added;
    }
    Ok(total)
}

/// `code check [path]` runs the agent-facing static checks and emits one JSON
/// report. It does not execute the program and does not change permissive
/// runtime dispatch; the exit status is the convenient shell signal for
/// whether the report contains an error.
fn cmd_check(args: Vec<String>) -> ExitCode {
    let writes = args.iter().any(|arg| arg == "--write-types");
    let mut observed_file = None;
    let mut rest = Vec::new();
    let mut words = args.into_iter();
    while let Some(arg) = words.next() {
        match arg.as_str() {
            "--write-types" => {}
            "--observed" => observed_file = words.next(),
            _ => rest.push(arg),
        }
    }
    let args = rest;
    if args.len() > 1 || args.first().is_some_and(|arg| arg.starts_with('-')) {
        eprintln!("{CHECK_HELP}");
        return ExitCode::FAILURE;
    }
    let path = args.into_iter().next().unwrap_or_else(|| ".".to_string());
    let entry = match entry_point(&path) {
        Ok(entry) => entry,
        Err(message) => {
            let diagnostic = code::diagnostics::Diagnostic {
                code: "input-error",
                severity: code::diagnostics::Severity::Error,
                message,
                handler: None,
                particle: None,
                target: None,
                field: None,
                expected: None,
                actual: None,
                suggestion: None,
                span: None,
                origin: None,
                declared_at: None,
                lacking: None,
            };
            println!("{}", render_check_report(&[diagnostic], None));
            return ExitCode::FAILURE;
        }
    };
    let program = match code::loader::load_located(
        &entry,
        &code::loader::PolicyResolver(code::loader::LinkPolicy::Any),
    ) {
        Ok(program) => program,
        Err(error) => {
            let diagnostic = code::diagnostics::Diagnostic {
                code: "load-error",
                severity: code::diagnostics::Severity::Error,
                message: error.message,
                handler: None,
                particle: None,
                target: None,
                field: None,
                expected: None,
                actual: None,
                suggestion: None,
                span: error.place.as_ref().map(|(span, _)| *span),
                origin: error.place.map(|(_, origin)| origin),
                declared_at: None,
                lacking: None,
            };
            println!("{}", render_check_report(&[diagnostic], None));
            return ExitCode::FAILURE;
        }
    };
    let project = match std::path::Path::new(&entry).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    if writes {
        let observed = match &observed_file {
            Some(file) => match std::fs::read_to_string(file) {
                Ok(text) => code::write_types::read_observed(&text),
                Err(e) => {
                    eprintln!("error: cannot read {file}: {e}");
                    return ExitCode::FAILURE;
                }
            },
            None => Default::default(),
        };
        let written = code::write_types::write_types(&program, &project, &observed);
        return match written.and_then(|report| Ok((report, loosen(&entry, &project, &observed)?))) {
            Ok((report, loosened)) => {
                if loosened > 0 {
                    println!(
                        "{loosened} place(s) loosened: `∪ Null` where some value leaves a field \
                         out, `…` where a handler is sent more than it names"
                    );
                }
                let total: usize = report.written.values().sum();
                for (file, count) in &report.written {
                    println!("{file}: {count} label(s) written");
                }
                println!(
                    "{total} label(s) written in {} file(s)",
                    report.written.len()
                );
                if !report.undecided.is_empty() {
                    println!(
                        "{} of them `Any`, where nothing in the program says what arrives — \
                         say what it is, or ask before you use it:",
                        report.undecided.len()
                    );
                    for field in &report.undecided {
                        println!("  {field}");
                    }
                }
                if !report.outside.is_empty() {
                    println!(
                        "{} part(s) of what modules answer may be anything, and are used as \
                         something — say so where they come in:",
                        report.outside.len()
                    );
                    for place in &report.outside {
                        println!("  {place}");
                    }
                }
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::FAILURE
            }
        };
    }
    let diagnostics = code::diagnostics::check_program(&program);
    let failed = code::diagnostics::has_errors(&diagnostics);
    println!(
        "{}",
        render_check_report(&diagnostics, program.origin.as_ref())
    );
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// `--strict` asked for the check that is now made without asking (3.0).
const STRICT_IS_GONE: &str = "error: there is no --strict any more: `code run` and `code build` \
     check every program first, so the flag can be dropped (--no-check turns the check off)";

/// `code trace [path] [-o <file>]` executes a program once and writes the
/// deterministic particle-boundary trace. The optional output file is kept
/// separate from stdout so a caller can choose a fixture path without having
/// to parse a status message out of the JSON stream.
fn cmd_trace(args: Vec<String>) -> ExitCode {
    let mut output: Option<PathBuf> = None;
    let mut compiled = false;
    let mut paths = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--compiled" => {
                compiled = true;
                index += 1;
            }
            "-o" | "--output" => {
                let Some(path) = args.get(index + 1) else {
                    eprintln!("{TRACE_HELP}");
                    return ExitCode::FAILURE;
                };
                output = Some(PathBuf::from(path));
                index += 2;
            }
            arg if arg.starts_with('-') => {
                eprintln!("error: code trace: unknown argument '{arg}'");
                return ExitCode::FAILURE;
            }
            _ => {
                paths.push(args[index].clone());
                index += 1;
            }
        }
    }
    if paths.len() > 1 {
        eprintln!("{TRACE_HELP}");
        return ExitCode::FAILURE;
    }
    let path = paths.pop().unwrap_or_else(|| ".".to_string());
    let entry = match entry_point(&path) {
        Ok(entry) => entry,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let traced = if compiled {
        code::trace_compiled_file(Path::new(&entry))
    } else {
        let (from, to) = (entry.clone(), output.clone());
        code::trace_file(Path::new(&entry), move |events, code| {
            if code != 0 {
                eprintln!("error: the traced program ended with {code}");
            }
            let traced = code == 0 && write_trace(&from, to.as_deref(), &events);
            std::process::exit(i32::from(!traced))
        })
    };
    let events = match traced {
        Ok(events) => events,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    match write_trace(&entry, output.as_deref(), &events) {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// Whether the trace is where it was asked for.
fn write_trace(entry: &str, output: Option<&Path>, events: &[code::trace::TraceEvent]) -> bool {
    let rendered = code::trace::render_trace(entry, events);
    if let Some(output) = output {
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!("error: cannot create '{}': {error}", parent.display());
                return false;
            }
        }
        if let Err(error) = std::fs::write(output, rendered) {
            eprintln!("error: cannot write '{}': {error}", output.display());
            return false;
        }
    } else {
        println!("{rendered}");
    }
    true
}

/// `code replay <trace> [path]` reads a trace and compares its replayable
/// boundaries with the answers from the current program. A mismatch is a
/// failed test, while skipped events are still included in the JSON report.
fn cmd_replay(args: Vec<String>) -> ExitCode {
    if args.is_empty() || args.len() > 2 || args.iter().any(|arg| arg.starts_with('-')) {
        eprintln!("{REPLAY_HELP}");
        return ExitCode::FAILURE;
    }
    let trace_path = PathBuf::from(&args[0]);
    let text = match std::fs::read_to_string(&trace_path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("error: cannot read '{}': {error}", trace_path.display());
            return ExitCode::FAILURE;
        }
    };
    let trace = match code::trace::parse_trace(&text) {
        Ok(trace) => trace,
        Err(message) => {
            eprintln!("invalid trace '{}': {message}", trace_path.display());
            return ExitCode::FAILURE;
        }
    };
    let path = args.get(1).map(String::as_str).unwrap_or(".");
    let entry = match entry_point(path) {
        Ok(entry) => entry,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let cases = match code::replay_file(Path::new(&entry), &trace.events) {
        Ok(cases) => cases,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let failed = cases
        .iter()
        .any(|case| case.outcome == code::trace::Outcome::Mismatch);
    println!("{}", code::trace::render_replay(&entry, &cases));
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn render_check_report(
    diagnostics: &[code::diagnostics::Diagnostic],
    origin: Option<&code::span::Origin>,
) -> String {
    let mut output = String::from("{\n  \"schema_version\": 1,\n  \"diagnostics\": [");
    if diagnostics.is_empty() {
        output.push_str("]\n}");
        return output;
    }
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("\n    {\n      \"code\": ");
        output.push_str(&json_quote(diagnostic.code));
        output.push_str(",\n      \"severity\": ");
        output.push_str(&json_quote(diagnostic.severity.as_str()));
        output.push_str(",\n      \"message\": ");
        output.push_str(&json_quote(&diagnostic.message));
        output.push_str(",\n      \"location\": ");
        output.push_str(&json_location(
            diagnostic.span,
            diagnostic.origin.as_ref().or(origin),
        ));
        output.push_str(",\n      \"declared_at\": ");
        let declared = diagnostic.declared_at.as_ref();
        output.push_str(&json_location(
            declared.map(|(span, _)| *span),
            declared.map(|(_, origin)| origin),
        ));
        output.push_str(",\n      \"handler\": ");
        output.push_str(&json_optional_string(&diagnostic.handler));
        output.push_str(",\n      \"particle\": ");
        output.push_str(&json_optional_string(&diagnostic.particle));
        output.push_str(",\n      \"target\": ");
        output.push_str(&json_optional_string(&diagnostic.target));
        output.push_str(",\n      \"field\": ");
        output.push_str(&json_optional_string(&diagnostic.field));
        output.push_str(",\n      \"expected\": ");
        output.push_str(&json_optional_string(&diagnostic.expected));
        output.push_str(",\n      \"actual\": ");
        output.push_str(&json_optional_string(&diagnostic.actual));
        output.push_str(",\n      \"suggestion\": ");
        output.push_str(&json_optional_string(&diagnostic.suggestion));
        output.push_str("\n    }");
    }
    if !diagnostics.is_empty() {
        output.push('\n');
    }
    output.push_str("  ]\n}");
    output
}

fn json_optional_string(value: &Option<String>) -> String {
    value
        .as_deref()
        .map(json_quote)
        .unwrap_or_else(|| "null".to_string())
}

fn json_location(span: Option<code::ast::Span>, origin: Option<&code::span::Origin>) -> String {
    let (Some(span), Some(origin)) = (span, origin) else {
        return "null".to_string();
    };
    let (line, column) = code::span::line_col(&origin.source, span.start);
    let (end_line, end_column) = code::span::line_col(&origin.source, span.end);
    format!(
        "{{\"file\": {}, \"line\": {}, \"column\": {}, \"end_line\": {}, \"end_column\": {}}}",
        json_quote(&origin.file),
        line,
        column,
        end_line,
        end_column,
    )
}

/// `code handlers [path]` describes the source handlers an agent can call.
///
/// The output is JSON by design: this command is a discovery surface for
/// tools, not a second language syntax. Loading goes through the same module
/// resolver as `run` and `build`, so linked `.code` sources are included in
/// the catalog and parse/resolution failures are reported consistently.
/// The program at `path`, and every module it links, as far as each says what
/// it is: what `code handlers` and `code doc` are made of.
fn described(
    path: &str,
) -> Result<
    (
        String,
        code::ast::Program,
        Vec<code::introspection::ModuleDescription>,
    ),
    String,
> {
    let entry = entry_point(path)?;
    let program = code::loader::load(
        &entry,
        &code::loader::PolicyResolver(code::loader::LinkPolicy::Any),
    )?;
    let mut modules = Vec::new();
    for (alias, path) in code::introspection::native_links(&program) {
        #[cfg(feature = "install")]
        let module = native_module_description(
            &alias,
            code::module_install::native_metadata_for(Path::new(&entry), Path::new(&path))?,
        );
        #[cfg(not(feature = "install"))]
        let module = {
            let _ = &path;
            native_module_description(&alias)
        };
        modules.push(module);
    }
    Ok((entry, program, modules))
}

fn cmd_handlers(args: Vec<String>) -> ExitCode {
    if args.len() > 1 || args.first().is_some_and(|arg| arg.starts_with('-')) {
        eprintln!("{HANDLERS_HELP}");
        return ExitCode::FAILURE;
    }
    let path = args.into_iter().next().unwrap_or_else(|| ".".to_string());
    let (_, program, natives) = match described(&path) {
        Ok(described) => described,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let handlers = code::introspection::describe_handlers(&program);
    let mut modules = code::introspection::describe_source_modules(&program);
    modules.extend(natives);
    let emits = code::introspection::module_targets(&program);
    println!("{}", render_handler_catalog(&handlers, &modules, &emits));
    ExitCode::SUCCESS
}

/// `code doc [path] [-o file] [--fragment]`.
fn cmd_doc(args: Vec<String>) -> ExitCode {
    let mut path = None;
    let mut out = "doc.html".to_string();
    let mut fragment = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fragment" => fragment = true,
            "-o" => match args.next() {
                Some(file) => out = file,
                None => {
                    eprintln!("error: -o needs a file\n\n{DOC_HELP}");
                    return ExitCode::FAILURE;
                }
            },
            flag if flag.starts_with('-') || path.is_some() => {
                eprintln!("error: unknown argument '{flag}'\n\n{DOC_HELP}");
                return ExitCode::FAILURE;
            }
            _ => path = Some(arg),
        }
    }
    let page = match doc_page(&path.unwrap_or_else(|| ".".to_string())) {
        Ok(page) => page,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let text = match fragment {
        true => code::doc::fragment(&page),
        false => code::doc::document(&page),
    };
    if out == "-" {
        print!("{text}");
        return ExitCode::SUCCESS;
    }
    if let Err(error) = std::fs::write(&out, text) {
        eprintln!("error: cannot write '{out}': {error}");
        return ExitCode::FAILURE;
    }
    println!("wrote {out}");
    ExitCode::SUCCESS
}

fn doc_page(path: &str) -> Result<code::doc::Page, String> {
    #[cfg(feature = "install")]
    if path.ends_with(".json") {
        return code::doc::of_module(&code::module_install::Manifest::read(Path::new(path))?);
    }
    let (entry, program, modules) = described(path)?;
    let title = match project_dir(path) {
        Some(dir) => directory_name(&dir),
        None => Path::new(path).file_stem().map_or_else(
            || path.to_string(),
            |stem| stem.to_string_lossy().into_owned(),
        ),
    };
    let home = Path::new(&entry).parent().unwrap_or(Path::new(""));
    let home = match home.as_os_str().is_empty() {
        true => Path::new("."),
        false => home,
    };
    let mut page = code::doc::of_program(&program, &title, home);
    page.modules = modules
        .into_iter()
        .map(|module| {
            // The contract is held to the module; a bare list was kept by hand.
            let known = module.capabilities.handler_contracts;
            let known = known.map(|known| known.into_iter().map(|handler| handler.name).collect());
            (module.name, known.unwrap_or(module.handlers))
        })
        .collect();
    Ok(page)
}

#[cfg(feature = "install")]
fn native_module_description(
    alias: &str,
    metadata: Option<code::module_install::NativeModuleMetadata>,
) -> code::introspection::ModuleDescription {
    let (handlers, capabilities) = match metadata {
        Some(metadata) => {
            let explicit = metadata.capabilities;
            let configuration = explicit
                .as_ref()
                .and_then(|capabilities| capabilities.configuration.clone())
                .map(
                    |configuration| code::introspection::ConfigurationDescription {
                        handler: configuration.handler,
                        fields: configuration.fields,
                    },
                )
                .or_else(|| {
                    metadata
                        .setup
                        .map(|handler| code::introspection::ConfigurationDescription {
                            handler,
                            fields: None,
                        })
                });
            let capabilities = code::introspection::ModuleCapabilityDescription {
                effects: explicit
                    .as_ref()
                    .and_then(|capabilities| capabilities.effects.clone()),
                configuration,
                timeouts: explicit.as_ref().and_then(|capabilities| {
                    capabilities.timeouts.as_ref().map(|timeouts| {
                        timeouts
                            .iter()
                            .map(|(handler, milliseconds)| {
                                code::introspection::TimeoutDescription {
                                    handler: handler.clone(),
                                    milliseconds: *milliseconds,
                                }
                            })
                            .collect()
                    })
                }),
                handler_contracts: explicit.and_then(|capabilities| capabilities.handler_contracts),
            };
            (metadata.handlers, capabilities)
        }
        None => (
            Vec::new(),
            code::introspection::ModuleCapabilityDescription {
                effects: None,
                configuration: None,
                timeouts: None,
                handler_contracts: None,
            },
        ),
    };
    code::introspection::ModuleDescription {
        name: alias.to_string(),
        kind: code::introspection::ModuleKind::Native,
        handlers,
        capabilities,
    }
}

#[cfg(not(feature = "install"))]
fn native_module_description(alias: &str) -> code::introspection::ModuleDescription {
    code::introspection::ModuleDescription {
        name: alias.to_string(),
        kind: code::introspection::ModuleKind::Native,
        handlers: Vec::new(),
        capabilities: code::introspection::ModuleCapabilityDescription {
            effects: None,
            configuration: None,
            timeouts: None,
            handler_contracts: None,
        },
    }
}

/// Renders the versioned handler-catalog schema without making `serde` a
/// dependency of the interpreter-only wasm build. Keep field order stable so
/// agents can diff the output and tests can treat it as a contract.
fn render_handler_catalog(
    handlers: &[code::introspection::HandlerDescription],
    modules: &[code::introspection::ModuleDescription],
    emits: &[String],
) -> String {
    let mut output = String::from("{\n  \"schema_version\": 2,\n  \"handlers\": [");
    for (index, handler) in handlers.iter().enumerate() {
        if index == 0 {
            output.push('\n');
        } else {
            output.push_str(",\n");
        }
        output.push_str(&render_handler(handler, "    "));
    }
    if !handlers.is_empty() {
        output.push('\n');
    }
    output.push_str("  ],\n  \"modules\": [");
    for (index, module) in modules.iter().enumerate() {
        if index == 0 {
            output.push('\n');
        } else {
            output.push_str(",\n");
        }
        output.push_str(&render_module(module, "    "));
    }
    if !modules.is_empty() {
        output.push('\n');
    }
    // Every name a `send … to <name>` reaches, sorted: linked aliases, and
    // names the file does not link — what a file expects the program around it
    // to provide. A variable holding an address looks the same and is listed
    // too; this reads the source, it does not run it.
    output.push_str("  ],\n  \"emits\": [");
    for (index, name) in emits.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        output.push_str(&json_quote(name));
    }
    output.push_str("]\n}");
    output
}

fn render_handler(handler: &code::introspection::HandlerDescription, base: &str) -> String {
    let field_base = format!("{base}  ");
    let field_indent = format!("{field_base}  ");
    let mut output = format!(
        "{base}{{\n{field_base}\"name\": {},\n{field_base}\"fields\": [",
        json_quote(&handler.name)
    );
    for (index, field) in handler.fields.iter().enumerate() {
        if index == 0 {
            output.push('\n');
        } else {
            output.push_str(",\n");
        }
        output.push_str(&format!(
            "{field_indent}{{\n{field_indent}  \"wire_name\": {},\n{field_indent}  \"binding_name\": {},\n{field_indent}  \"type\": {}\n{field_indent}}}",
            json_quote(&field.wire_name),
            json_optional_string(&field.binding_name),
            json_optional_string(&field.type_name),
        ));
    }
    if !handler.fields.is_empty() {
        output.push('\n');
    }
    output.push_str(&format!("{field_base}]"));
    if handler.other_fields {
        output.push_str(&format!(",\n{field_base}\"other_fields\": true"));
    }
    let answers: Vec<String> = handler
        .answers
        .iter()
        .map(|answer| {
            let others = match answer.other_fields {
                true => ", \"other_fields\": true",
                false => "",
            };
            format!(
                "\n{field_indent}{{\"name\": {}, \"fields\": {}{others}}}",
                json_quote(&answer.name),
                json_fields(&answer.fields)
            )
        })
        .collect();
    let end = match answers.is_empty() {
        true => String::new(),
        false => format!("\n{field_base}"),
    };
    output.push_str(&format!(
        ",\n{field_base}\"answers\": [{}{end}]",
        answers.join(",")
    ));
    if handler.other_answers {
        output.push_str(&format!(",\n{field_base}\"other_answers\": true"));
    }
    output.push_str(&format!("\n{base}}}"));
    output
}

fn render_module(module: &code::introspection::ModuleDescription, base: &str) -> String {
    let child = format!("{base}  ");
    let mut output = format!(
        "{base}{{\n{child}\"name\": {},\n{child}\"kind\": {},\n{child}\"handlers\": [",
        json_quote(&module.name),
        json_quote(module.kind.as_str()),
    );
    for (index, handler) in module.handlers.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        output.push_str(&json_quote(handler));
    }
    output.push_str("],\n");
    output.push_str(&format!("{child}\"capabilities\": {{\n"));
    let capability_base = format!("{child}  ");
    output.push_str(&format!(
        "{capability_base}\"effects\": {},\n",
        json_optional_strings(&module.capabilities.effects)
    ));
    output.push_str(&format!(
        "{capability_base}\"configuration\": {},\n",
        json_configuration(&module.capabilities.configuration)
    ));
    output.push_str(&format!(
        "{capability_base}\"timeouts\": {},\n",
        json_timeouts(&module.capabilities.timeouts)
    ));
    output.push_str(&format!(
        "{capability_base}\"handler_contracts\": {}\n",
        json_handler_contracts(&module.capabilities.handler_contracts, &capability_base)
    ));
    output.push_str(&format!("{child}}}\n{base}}}"));
    output
}

fn json_optional_strings(value: &Option<Vec<String>>) -> String {
    value
        .as_ref()
        .map(|values| {
            format!(
                "[{}]",
                values
                    .iter()
                    .map(|value| json_quote(value))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .unwrap_or_else(|| "null".to_string())
}

fn json_configuration(value: &Option<code::introspection::ConfigurationDescription>) -> String {
    let Some(configuration) = value else {
        return "null".to_string();
    };
    format!(
        "{{\"handler\": {}, \"fields\": {}}}",
        json_quote(&configuration.handler),
        json_optional_fields(&configuration.fields)
    )
}

fn json_optional_fields(value: &Option<Vec<code::introspection::FieldDescription>>) -> String {
    let fields = value.as_deref().map(json_fields);
    fields.unwrap_or_else(|| "null".to_string())
}

fn json_fields(fields: &[code::introspection::FieldDescription]) -> String {
    let each = fields.iter().map(|field| {
        format!(
            "{{\"wire_name\": {}, \"binding_name\": {}, \"type\": {}}}",
            json_quote(&field.wire_name),
            json_optional_string(&field.binding_name),
            json_optional_string(&field.type_name),
        )
    });
    format!("[{}]", each.collect::<Vec<_>>().join(", "))
}

fn json_timeouts(value: &Option<Vec<code::introspection::TimeoutDescription>>) -> String {
    value
        .as_ref()
        .map(|timeouts| {
            format!(
                "{{{}}}",
                timeouts
                    .iter()
                    .map(|timeout| {
                        format!("{}: {}", json_quote(&timeout.handler), timeout.milliseconds)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .unwrap_or_else(|| "null".to_string())
}

fn json_handler_contracts(
    value: &Option<Vec<code::introspection::HandlerDescription>>,
    base: &str,
) -> String {
    let Some(contracts) = value else {
        return "null".to_string();
    };
    if contracts.is_empty() {
        return "[]".to_string();
    }
    let item_base = format!("{base}  ");
    let rendered = contracts
        .iter()
        .map(|contract| render_handler(contract, &item_base))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("[\n{rendered}\n{base}]")
}

/// Quotes one string for the catalog's JSON output. Non-ASCII text can stay
/// as UTF-8; JSON only requires escaping quotes, backslashes, controls, and
/// the five short control escapes below.
fn json_quote(value: &str) -> String {
    let mut quoted = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\u{08}' => quoted.push_str("\\b"),
            '\u{0c}' => quoted.push_str("\\f"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            character if character <= '\u{1f}' => {
                quoted.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

/// `code format <path>...` rewrites in place; `--check` writes nothing and
/// exits non-zero if anything would change. A path may be a directory, walked
/// for `*.code`.
///
/// Never calls the loader: this lexes and parses *one file's text*, so a file
/// that `link`s a module which isn't installed still formats — resolving
/// anything is not the formatter's business.
///
/// A file that does not parse fails, unless its name starts with `fail_`:
/// such a fixture may be a deliberate parse error, with no layout to
/// canonicalize, so it is reported and **skipped**. Every other one is a
/// broken file, and a CI gate that passed over it would say it was fine.
fn cmd_format(args: Vec<String>) -> ExitCode {
    let check = args.iter().any(|a| a == "--check");
    let paths: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if paths.is_empty() {
        eprintln!("usage: code format [--check] <path>...");
        return ExitCode::FAILURE;
    }

    let mut files = Vec::new();
    for path in paths {
        collect_code_files(Path::new(path), &mut files);
    }
    files.sort();

    let mut changed = Vec::new();
    let mut failed = false;
    for file in &files {
        let src = match std::fs::read_to_string(file) {
            Ok(src) => src,
            Err(e) => {
                eprintln!("error: cannot read {}: {e}", file.display());
                failed = true;
                continue;
            }
        };
        let deliberate = file
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("fail_"));
        // One that fails by a spelling the language refuses keeps it.
        let formatted = match deliberate {
            true => code::format::format(&src),
            false => code::format::format_typed(&src),
        };
        let formatted = match formatted {
            Ok(formatted) => formatted,
            // A deliberate failure is only reported — see the doc comment
            // above.
            Err(e) => {
                if deliberate {
                    eprintln!("skipped {} ({})", file.display(), e.msg);
                } else {
                    eprintln!("error: {} does not parse ({})", file.display(), e.msg);
                    failed = true;
                }
                continue;
            }
        };
        if formatted == src {
            continue;
        }
        changed.push(file.clone());
        if !check {
            if let Err(e) = std::fs::write(file, &formatted) {
                eprintln!("error: cannot write {}: {e}", file.display());
                failed = true;
            }
        }
    }

    if check && !changed.is_empty() {
        for file in &changed {
            eprintln!("would reformat {}", file.display());
        }
        eprintln!("{} file(s) need formatting", changed.len());
        return ExitCode::FAILURE;
    }
    if !check && !changed.is_empty() {
        println!("formatted {} file(s)", changed.len());
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Every `*.code` at or under `path`. A file is taken as given whatever its
/// extension — an explicitly named file is an explicit request — while a
/// directory is filtered, so `code format tests/` doesn't try to rewrite the
/// `.so` modules sitting beside the fixtures.
fn collect_code_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else {
            eprintln!("error: cannot read directory {}", path.display());
            return;
        };
        for entry in entries.filter_map(|e| e.ok()) {
            let child = entry.path();
            if child.is_dir() || child.extension().is_some_and(|x| x == "code") {
                collect_code_files(&child, out);
            }
        }
    } else if path.exists() {
        out.push(path.to_path_buf());
    } else {
        eprintln!("error: no such path: {}", path.display());
    }
}

#[cfg(feature = "llvm")]
/// Where an artifact goes when `-o` is not given: **always a `build/`
/// directory beside what was named**, holding a file named after it.
///
/// ```text
/// code build                -> build/<this directory>
/// code build demo           -> demo/build/demo
/// code build x.code         -> build/x
/// code build src/x.code     -> src/build/x
/// ```
///
/// One rule for both kinds of path, which is what makes it predictable: the
/// artifact is never dropped loose next to the source, and `build/` is always
/// where you just looked. Deleting a build is deleting one directory, and
/// `code init`'s `.gitignore` already ignores every one of them (a bare
/// `build/` pattern matches at any depth).
fn default_output_path(input: &str, target: BuildTarget) -> PathBuf {
    let path = Path::new(input);
    let (dir, stem) = match project_dir(input) {
        // A directory: its own `build/`, named for the directory.
        Some(dir) => {
            let name = directory_name(&dir);
            (dir, name)
        }
        // A file: the `build/` beside it, named for the file.
        None => {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "a.out".to_string());
            let dir = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                _ => PathBuf::from("."),
            };
            (dir, stem)
        }
    };
    dir.join(BUILD_DIR).join(artifact_name(&stem, target))
}

/// The filename an artifact takes when `-o` is not given. The extension
/// follows the target rather than always being the bare stem: an executable
/// has none, but a library should look like one.
#[cfg(feature = "llvm")]
fn artifact_name(stem: &str, target: BuildTarget) -> String {
    match target {
        BuildTarget::Exe => format!("{stem}{}", std::env::consts::EXE_SUFFIX),
        BuildTarget::Shared => format!("lib{stem}.so"),
        BuildTarget::Static => format!("lib{stem}.a"),
        BuildTarget::Wasm => format!("{stem}.wasm"),
    }
}

/// `code run`: the program built, from the shared cache when
/// it was built before, and started — the same arguments, environment,
/// standard streams and exit status as the interpreter's. A program that
/// cannot be built here (no LLVM in this build, no linker, a program the
/// compiler refuses) is interpreted instead, so its errors read exactly as
/// they always have.
fn run_built(path: &str, checked: bool, words: &[String]) -> ExitCode {
    #[cfg(feature = "llvm")]
    if let Some(exe) = code::run_executable(Path::new(path), checked) {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let e = std::process::Command::new(&exe).args(words).exec();
            eprintln!("note: could not start the built program ({e}); interpreting it");
        }
        #[cfg(not(unix))]
        match std::process::Command::new(&exe).args(words).status() {
            Ok(status) => {
                return match status.code() {
                    Some(code) => ExitCode::from(code as u8),
                    None => ExitCode::FAILURE,
                };
            }
            Err(e) => eprintln!("note: could not start the built program ({e}); interpreting it"),
        }
    }
    run_interpreted(path, checked, words)
}

/// Interprets here, in this process — whose arguments are `code`'s, the
/// program's own `words` last. `env`'s `Args` reads the process's, so it is
/// told where they start (see `args` in `crates/modules/env`).
fn run_interpreted(path: &str, checked: bool, words: &[String]) -> ExitCode {
    let from = std::env::args_os().count() - words.len();
    std::env::set_var("CODE_ARGS_FROM", format!("{}:{from}", std::process::id()));
    run_file(path, checked)
}

fn run_file(path: &str, checked: bool) -> ExitCode {
    // The path, not the text: `link` resolves relative to the file doing the
    // linking, so reading the source here and passing a string would lose the
    // only thing module resolution has to work from.
    match code::run_program(Path::new(path), checked) {
        // Silent on success: a program's observable output is whatever it
        // itself emits (through a linked module such as `console`), not a
        // dump of its final bindings. A failure nobody takes is lost
        // (`interpreter::Unowned`); one that kept it from starting is not.
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(feature = "llvm")]
fn build_file(
    path: &str,
    target: BuildTarget,
    out: &Path,
    release: bool,
    checked: bool,
) -> ExitCode {
    let compile = if checked {
        code::compile_checked_file
    } else {
        code::compile_file
    };
    match compile(Path::new(path), target, out, release) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `code install <name-or-url> [--global]` — download a module's artifact
/// for this platform, verify its sha256 against the manifest, lay it down
/// under the project's (or `~/.code`'s) `modules/<name>/<version>/`, and pin
/// it in `.code/lock.json`. A first-party name resolves to this binary's own
/// release, since one tag publishes the CLI and every module at one version;
/// community modules come by the URL of their manifest (not a release page —
/// that serves HTML, not JSON).
#[cfg(feature = "install")]
fn cmd_install(mut args: Vec<String>) -> ExitCode {
    use code::module_install::{self, InstallScope};

    let mut global = false;
    let mut platform: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    // Popped, so the list is read back to front; `--platform`'s value is
    // therefore the item *before* it, which is already on `positionals`.
    while let Some(arg) = args.pop() {
        match arg.as_str() {
            "--global" => global = true,
            // `wasm32` for an application that runs in a browser: it has no
            // host to detect, and the machine doing the building is not it.
            "--platform" => match positionals.pop() {
                Some(value) => platform = Some(value),
                None => {
                    eprintln!("error: --platform needs a value, e.g. --platform wasm32");
                    return ExitCode::FAILURE;
                }
            },
            other => positionals.push(other.to_string()),
        }
    }
    positionals.reverse();
    if positionals.is_empty() && !global && platform.is_none() {
        return install_locked(false);
    }
    if positionals.len() != 1 {
        eprintln!("usage: code install <name-or-url> [--global] [--platform <platform>]");
        return ExitCode::FAILURE;
    }
    let reference = positionals.pop().expect("checked above");

    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("error: cannot determine the current directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    let scope = if global {
        InstallScope::Global
    } else {
        InstallScope::Project
    };

    match module_install::install(
        &cwd,
        &reference,
        scope,
        env!("CARGO_PKG_VERSION"),
        platform.as_deref(),
    ) {
        Ok(installed) => {
            println!(
                "installed {}@{} (sha256 {})",
                installed.name, installed.version, installed.sha256
            );
            println!("  {}", installed.path.display());
            if let Some(source) = &installed.community {
                println!("  a community module, from {source}");
            }
            // The bytes land under modules/<name>/<version>/ keeping their
            // platform-suffixed release asset name, but `link` can name the
            // module itself — the resolver maps `<name>.so` back to the
            // pinned asset through .code/lock.json. Both spellings resolve;
            // this is the tidy one.
            let ext = installed
                .path
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_else(|| "so".to_string());
            // With its native archive beside it, the module can be named and
            // each build link it the way it should.
            if ext == "so" && installed.path.with_extension("a").is_file() {
                println!(
                    "link it with:  link \"{}\" as <alias>   (linked in, or opened, as the build needs)",
                    installed.name
                );
            } else {
                println!(
                    "link it with:  link \"{}.{ext}\" as <alias>",
                    installed.name
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `code upgrade` — the project's modules, from this binary's own release.
#[cfg(feature = "install")]
fn cmd_upgrade(args: Vec<String>) -> ExitCode {
    if !args.is_empty() {
        eprintln!("usage: code upgrade");
        return ExitCode::FAILURE;
    }
    install_locked(true)
}

#[cfg(feature = "install")]
fn install_locked(upgrade: bool) -> ExitCode {
    let done = std::env::current_dir()
        .map_err(|e| format!("cannot determine the current directory: {e}"))
        .and_then(|cwd| {
            code::module_install::install_locked(&cwd, upgrade, env!("CARGO_PKG_VERSION"))
        });
    let done = match done {
        Ok(done) => done,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if done.is_empty() {
        println!("no modules installed here");
    }
    let mut code = ExitCode::SUCCESS;
    for (name, result) in done {
        match result {
            Ok(installed) => println!("installed {}@{}", installed.name, installed.version),
            Err(e) => {
                eprintln!("error: {name}: {e}");
                code = ExitCode::FAILURE;
            }
        }
    }
    code
}

/// `code uninstall <name>` — drop the lock entry and delete the installed
/// bytes in both scopes. Idempotent: uninstalling what is not installed
/// reports rather than errors.
#[cfg(feature = "install")]
fn cmd_uninstall(args: Vec<String>) -> ExitCode {
    use code::module_install;

    if args.len() != 1 {
        eprintln!("usage: code uninstall <name>");
        return ExitCode::FAILURE;
    }
    let name = args.into_iter().next().expect("checked above");
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("error: cannot determine the current directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    match module_install::uninstall(&cwd, &name) {
        Ok(notes) => {
            for note in notes {
                println!("{note}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `code list` — installed modules (from the nearest lockfile, with their
/// bytes checked for presence) and available ones. The available list is the
/// first-party modules at this binary's own version, so it needs no network.
#[cfg(feature = "install")]
fn cmd_list() -> ExitCode {
    use code::module_install::{self, InstallScope};

    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("error: cannot determine the current directory: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!("installed:");
    let mut any_installed = false;
    if let Some(lock_path) = module_install::lockfile_path(&cwd) {
        if let Ok(lock) = module_install::read_lockfile(&lock_path) {
            for (name, entry) in &lock.modules {
                any_installed = true;
                let present = [InstallScope::Project, InstallScope::Global]
                    .iter()
                    .copied()
                    .filter_map(|scope| module_install::modules_root(&cwd, scope))
                    .any(|root| root.join(&entry.name).join(&entry.version).is_dir());
                let marker = if present { "" } else { " (bytes missing)" };
                let scope_marker = if entry.global { " [global]" } else { "" };
                println!("  {name}@{}{marker}{scope_marker}", entry.version);
            }
        }
    }
    if !any_installed {
        println!("  (none)");
    }

    println!("available:");
    for name in module_install::FIRST_PARTY {
        println!("  {name}@{}", env!("CARGO_PKG_VERSION"));
    }
    ExitCode::SUCCESS
}
