// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
#[cfg(feature = "llvm")]
mod alias;
pub mod apart;
/// What a program means, apart from which build this is: it moves only in a
/// commit that changes the language. The first number says a program that ran
/// may no longer, the second that something was added. `scripts/promise.py`
/// holds the tree to it (docs/reference/versions.md).
pub const LANGUAGE_VERSION: &str = "1.0";

pub mod ast;
pub mod cache;
#[cfg(feature = "llvm")]
pub mod codegen;
#[cfg(all(feature = "llvm", feature = "install"))]
mod contract;
pub mod debug;
pub mod diagnostics;
pub mod doc;
mod doubts;
pub mod entry;
mod failures;
pub mod flows;
pub mod format;
mod held;
pub mod infer;
pub mod interpreter;
pub mod introspection;
mod kinds;
mod lacks;
pub mod lexer;
pub mod links;
pub mod loader;
pub mod loosen;
#[cfg(feature = "install")]
pub mod module_install;
#[cfg(feature = "native-modules")]
pub mod native;
#[cfg(target_arch = "wasm32")]
mod page_clock;
pub mod parser;
pub mod paths;
#[cfg(feature = "repl")]
pub mod repl;
#[cfg(feature = "llvm")]
mod run_cache;
#[cfg(feature = "llvm")]
mod run_inputs;
mod sent;
pub mod session;
mod shows;
pub mod span;
#[cfg(feature = "llvm")]
mod split;
pub mod symbols;
pub mod timings;
mod together;
pub mod trace;
pub mod types;
pub mod value;
pub mod verify;
pub mod write_types;

use std::path::Path;

use interpreter::Environment;
use loader::{FilesystemResolver, NoModules};

/// Run a program from a file. The path is not just a convenience: `link`
/// resolves relative to the file doing the linking, so a program that links
/// anything can only be run through an entry point that knows where it lives.
pub fn run_file(path: &Path) -> Result<Environment, String> {
    let program = loader::load(&path.display().to_string(), &FilesystemResolver)?;
    interpreter::run(&program)
}

/// `run_file`, refusing first what can be proven wrong before it runs
/// (`diagnostics::refuse_errors`): what `code run` does.
pub fn run_checked_file(path: &Path) -> Result<Environment, String> {
    let program = loader::load(&path.display().to_string(), &FilesystemResolver)?;
    diagnostics::refuse_errors(&program)?;
    interpreter::run(&program)
}

/// What `code run` does with a program: `run_file`, or with `checked`
/// `run_checked_file`, where a failure nobody takes is lost
/// (`interpreter::Unowned`), unless `CODE_TEST` is set.
pub fn run_program(path: &Path, checked: bool) -> Result<(), String> {
    let program = loader::load(&path.display().to_string(), &FilesystemResolver)?;
    if checked {
        diagnostics::refuse_errors(&program)?;
    }
    let env = Environment::default();
    env.set_unowned(interpreter::Unowned::asked_for());
    env.ends_with(|code| std::process::exit(code.into()));
    interpreter::run_with(&program, env).map(|_| ())
}

/// Run a program from source text alone, with no module story — `link` in it
/// is refused rather than resolved. This is what a host without a filesystem
/// uses (`crates/code-wasm`, and so the playground).
pub fn run_source(src: &str) -> Result<Environment, String> {
    interpreter::run(&load_source(src)?)
}

/// `run_source`, refusing first what can be proven wrong
/// (`diagnostics::refuse_errors`): what the playground does.
pub fn run_checked_source(src: &str) -> Result<Environment, String> {
    let program = load_source(src)?;
    diagnostics::refuse_errors(&program)?;
    interpreter::run(&program)
}

fn load_source(src: &str) -> Result<ast::Program, String> {
    let resolver = NoModules {
        entry_identity: "<source>".to_string(),
        entry_text: src.to_string(),
    };
    loader::load("<source>", &resolver)
}

/// Run a program and record every particle boundary it crossed, in call
/// order. The program runs exactly as `run_file` runs it — same loader, same
/// handlers, same linked modules — so what a trace reports is real behavior
/// rather than a model of it (see `trace`'s module docs for the boundaries
/// this slice deliberately does not record yet).
///
/// A program that `Exit`s does not come back here: `ended` is given what it
/// crossed until then and its status, and has to end the process.
pub fn trace_file(
    path: &Path,
    ended: impl Fn(Vec<trace::TraceEvent>, u8) + 'static,
) -> Result<Vec<trace::TraceEvent>, String> {
    let program = loader::load(&path.display().to_string(), &FilesystemResolver)?;
    let recorder = std::rc::Rc::new(trace::Recorder::of(&program));
    let env = Environment::default();
    env.record_trace(std::rc::Rc::clone(&recorder));
    let until = std::rc::Rc::clone(&recorder);
    env.ends_with(move |code| ended(until.events(), code));
    interpreter::run_with(&program, env)?;
    Ok(recorder.events())
}

/// Compile and execute an instrumented native executable, then read its
/// boundary snapshots through the same schema as interpreted tracing.
#[cfg(feature = "llvm")]
pub fn trace_compiled_file(path: &Path) -> Result<Vec<trace::TraceEvent>, String> {
    use std::{
        fs,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "code-trace-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // Refuse a stale directory instead of following files somebody left there.
    fs::create_dir(&dir).map_err(|e| format!("create trace directory: {e}"))?;
    let result = (|| {
        let executable = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let transport = dir.join("trace.json");
        compile::compile_file_traced(path, BuildTarget::Exe, &executable, false, true)?;
        let status = Command::new(&executable)
            .env("CODE_TRACE_FILE", &transport)
            .status()
            .map_err(|e| format!("execute traced program: {e}"))?;
        if !status.success() {
            return Err(format!("compiled trace program failed ({status})"));
        }
        let text =
            fs::read_to_string(&transport).map_err(|e| format!("read execution trace: {e}"))?;
        let mut recorded = trace::parse_trace(&text)?;
        for event in &mut recorded.events {
            event.particle_class = trace::class_of(&event.particle).to_string();
        }
        Ok(recorded.events)
    })();
    let _ = fs::remove_dir_all(dir);
    result
}

#[cfg(not(feature = "llvm"))]
pub fn trace_compiled_file(_path: &Path) -> Result<Vec<trace::TraceEvent>, String> {
    Err("compiled tracing requires LLVM support".into())
}

/// Re-ask every root boundary a trace recorded that went to one of the
/// program's own files, against the program as it is now, and compare the
/// answers by value.
///
/// The program is run first, in full: a handler is entitled to the top-level
/// bindings and linked aliases its file declared, so replaying against a
/// program that has not run would be replaying against a different program.
/// Boundaries that are not roots are reported as skipped rather than driven
/// out of context — see `trace::is_replayable`.
pub fn replay_file(
    path: &Path,
    events: &[trace::TraceEvent],
) -> Result<Vec<trace::ReplayCase>, String> {
    let program = loader::load(&path.display().to_string(), &FilesystemResolver)?;
    let env = interpreter::run(&program)?;
    let files = links::in_reach(&program, 0);
    let to = |event: &trace::TraceEvent| trace::named(&event.target).to_string();
    let there = |event: &trace::TraceEvent| {
        event.target == "this" || files.values().any(|name| *name == to(event))
    };
    let mut cases = Vec::new();
    for event in events {
        if !trace::is_replayable(event) || !there(event) {
            cases.push(trace::ReplayCase {
                sequence: event.sequence,
                target: event.target.clone(),
                particle_class: event.particle_class.clone(),
                outcome: trace::Outcome::Skipped,
                expected: event.answer.clone(),
                actual: value::Value::Null,
                reason: Some(if event.depth > 0 {
                    "a nested boundary is reached by replaying its root".to_string()
                } else if trace::is_replayable(event) {
                    format!("the program links no file as '{}'", to(event))
                } else {
                    format!("'{}' is not this program's own handler table", event.target)
                }),
            });
            continue;
        }
        let actual = match files.iter().find(|(_, name)| **name == *to(event)) {
            Some((file, _)) if event.target != "this" => {
                interpreter::ask_file(&event.particle, *file, &env)
            }
            _ => interpreter::ask_program(&event.particle, &env),
        };
        let outcome = if actual == event.answer {
            trace::Outcome::Match
        } else {
            trace::Outcome::Mismatch
        };
        cases.push(trace::ReplayCase {
            sequence: event.sequence,
            target: event.target.clone(),
            particle_class: event.particle_class.clone(),
            outcome,
            expected: event.answer.clone(),
            actual,
            reason: None,
        });
    }
    Ok(cases)
}

#[cfg(feature = "llvm")]
mod compile {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use crate::ast::{NativeFormat, Program, Stmt};
    use crate::codegen::{self, BuildTarget};
    use crate::loader;

    /// Runtime support functions (`code_number`, `code_array`, ...) that
    /// every compiled program links against — embedded so `code build`
    /// works regardless of the current directory or install location.
    const RUNTIME_C: &str = include_str!("runtime.c");
    /// The native-module ABI header `runtime.c` `#include`s — embedded
    /// alongside it and written next to it so that `#include` resolves
    /// regardless of where `code build` runs from.
    const CODE_ABI_H: &str = include_str!("code_abi.h");
    /// Freestanding libc-shaped helpers used only by the wasm runtime build.
    const WASM_SHIM_H: &str = include_str!("wasm_shim.h");
    /// `runtime.c` compiled `-O2` when `code` itself was built (`build.rs`),
    /// for this machine and for wasm32. Compiling it inside
    /// every build used to be most of a small program's build time, and was
    /// done without optimisation. Empty when `build.rs` had no compiler for
    /// it; then `runtime_object` compiles it once and caches it.
    const RUNTIME_EXE_O: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime-exe.o"));
    const RUNTIME_SHARED_O: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime-shared.o"));
    const RUNTIME_WASM_O: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime-wasm32.o"));
    /// The flags `build.rs` compiles the runtime with — the fallback must
    /// make the same objects (see `build.rs` for why exe and shared differ).
    // Windows has neither flag: its code is placed where it is loaded, and
    // its threads are always there.
    #[cfg(not(windows))]
    const EXE_RUNTIME_FLAGS: &[&str] = &["-O2", "-fPIE", "-pthread"];
    #[cfg(not(windows))]
    const SHARED_RUNTIME_FLAGS: &[&str] = &["-O2", "-fPIC", "-pthread"];
    #[cfg(windows)]
    const EXE_RUNTIME_FLAGS: &[&str] = &["-O2"];
    #[cfg(windows)]
    const SHARED_RUNTIME_FLAGS: &[&str] = &["-O2"];
    const WASM_RUNTIME_FLAGS: &[&str] = &[
        "--target=wasm32-unknown-unknown",
        "-O2",
        "-nostdlib",
        "-fno-builtin",
        "-DCODE_WASM",
    ];
    /// The language's own half of a page: the four functions a host with no
    /// operating system has to supply, and the wiring that lets a page fire a
    /// particle back.
    ///
    /// Embedded for the same reason as the three above, and belonging to a
    /// build for a stronger one: a `.wasm` and the JavaScript that answers its
    /// imports are one artifact in two pieces. The compiler knows which
    /// runtime it linked and which modules went in, so the half that answers
    /// them cannot be a version behind — it came out of the same binary in
    /// the same second.
    const WEB_RUNTIME_JS: &str = include_str!("../web/runtime.mjs");
    /// Where the module halves go, verbatim, inside `PARTS`.
    const WEB_PARTS_MARK: &str = "//__CODE_WEB_PARTS__";
    /// Each browser module's own half, by the prefix its `.a` exports under.
    ///
    /// A module is two pieces of code and keeps them together — its
    /// `page.mjs` sits beside its Rust — so this table is a list of which
    /// modules have a page half at all, not a second implementation of
    /// them. A module whose wasm answers everything itself (`math`, `strings`,
    /// `arrays`, `json`) has no page half and is not listed.
    ///
    /// Embedded rather than read out of the archive the program linked, which
    /// is the honest limit here: **a module from outside this repository
    /// cannot bring its own half.** Putting it inside the `.a` was tried and
    /// makes the wasm linker warn on every build ("archive member is neither
    /// Wasm object file nor LLVM bitcode"); the way out is a second published
    /// asset beside the archive, which is release, install and lockfile work
    /// nobody needs yet.
    const WEB_MODULE_PARTS: &[(&str, &str)] = &[
        ("canvas", include_str!("../crates/modules/canvas/page.mjs")),
        (
            "clipboard",
            include_str!("../crates/modules/clipboard/page.mjs"),
        ),
        (
            "console",
            include_str!("../crates/modules/console/page.mjs"),
        ),
        ("dom", include_str!("../crates/modules/dom/page.mjs")),
        ("guest", include_str!("../crates/modules/guest/page.mjs")),
        (
            "net_client",
            include_str!("../crates/modules/net_client/page.mjs"),
        ),
        (
            "http_client",
            include_str!("../crates/modules/http_client/page.mjs"),
        ),
        (
            "indexeddb",
            include_str!("../crates/modules/indexeddb/page.mjs"),
        ),
        ("media", include_str!("../crates/modules/media/page.mjs")),
        (
            "objects",
            include_str!("../crates/modules/objects/page.mjs"),
        ),
        ("random", include_str!("../crates/modules/random/page.mjs")),
        ("router", include_str!("../crates/modules/router/page.mjs")),
        (
            "telemetry",
            include_str!("../crates/modules/telemetry/page.mjs"),
        ),
        (
            "storage",
            include_str!("../crates/modules/storage/page.mjs"),
        ),
        ("time", include_str!("../crates/modules/time/page.mjs")),
        ("timer", include_str!("../crates/modules/timer/page.mjs")),
    ];

    /// The modules that once asked the page and, since 2.38, answer in their
    /// own wasm: the page has no half for them any more.
    const MODULES_WITHOUT_PAGE_HALF: &[&str] = &["arrays", "json", "math", "strings"];

    /// Refuses an archive of one of those from before 2.38. It would link
    /// without a word, ask a page that no longer answers, and end the program
    /// in the browser at its first call; a module's version is pinned apart
    /// from the compiler's, so the two do meet. Told by what the archive
    /// calls, not by a version it does not carry.
    fn refuse_module_that_asks_for_a_removed_page_half(
        path: &str,
        prefix: &str,
    ) -> Result<(), String> {
        if !MODULES_WITHOUT_PAGE_HALF.contains(&prefix) {
            return Ok(());
        }
        const PAGE_CALL: &[u8] = b"code_web_ask";
        let archive = fs::read(path).map_err(|e| format!("read '{path}': {e}"))?;
        if !archive.windows(PAGE_CALL.len()).any(|at| at == PAGE_CALL) {
            return Ok(());
        }
        Err(format!(
            "cannot link '{path}' for the browser: this build of '{prefix}' is from before \
             2.38 and asks the page for its answers, and a page has no '{prefix}' of its own \
             any more — install '{prefix}' 2.38.0 or newer"
        ))
    }

    /// Distinguishes concurrent builds *within* one process; the pid
    /// distinguishes them across processes. See `scratch_dir`.
    static BUILD_SEQ: AtomicU64 = AtomicU64::new(0);

    /// WebAssembly implementations cap a function at 50,000 parameters and
    /// locals combined. A module over this limit can be linked successfully
    /// yet rejected by every browser before any application code runs.
    const WASM_MAX_FUNCTION_LOCALS: u64 = 50_000;

    /// A private directory for one build's intermediate files.
    ///
    /// Unique per build, and that is load-bearing rather than tidiness:
    /// `runtime.c` does `#include "code_abi.h"`, so the header has to sit
    /// beside it under exactly that name. Writing both next to `exe_path`
    /// — as this used to — meant two `code build` runs sharing an output
    /// directory raced, and whichever finished first deleted the header the
    /// other was still compiling against (`fatal error: code_abi.h: No such
    /// file or directory`). A `make -j` over several programs, or a test
    /// harness compiling fixtures in parallel, hits that for real.
    ///
    /// Keeping the object file here too means a build no longer leaves
    /// `<name>.o`, `<name>.runtime.c`, and `code_abi.h` beside the binary it
    /// produced.
    fn scratch_dir() -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!(
            "code-build-{}-{}",
            std::process::id(),
            BUILD_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        // A leftover directory from a previous run that crashed before its
        // cleanup is harmless: every file in it is overwritten below.
        fs::create_dir_all(&dir).map_err(|e| format!("create build directory: {e}"))?;
        Ok(dir)
    }

    /// Compile a program from a file into the artifact named by `target`
    /// at `out_path`, via LLVM object codegen (see `codegen.rs`). The
    /// generated object is byte-identical for all three native containers —
    /// codegen asks for `RelocMode::PIC`, which `-shared` needs anyway — so
    /// the target changes only the link step: `cc` for `Exe`, `cc -shared`
    /// for `Shared`, `ar rcs` for `Static` (deliberately plain containers, not
    /// module-ABI libraries). Takes a path for the same reason `run_file` does —
    /// `link` resolves relative to it.
    ///
    /// `release` selects the LLVM optimization level — native development
    /// builds use `-O0`, wasm development builds use the smallest safe `-O1`
    /// pipeline, and release builds use `-O2`. It changes only how the object
    /// is compiled, never what the program means.
    pub fn compile_file(
        source_path: &Path,
        target: BuildTarget,
        out_path: &Path,
        release: bool,
    ) -> Result<(), String> {
        compile_file_traced(source_path, target, out_path, release, false)
    }

    /// `compile_file`, refusing first what can be proven wrong before the
    /// program runs (`diagnostics::refuse_errors`): what `code build` does.
    pub fn compile_checked_file(
        source_path: &Path,
        target: BuildTarget,
        out_path: &Path,
        release: bool,
    ) -> Result<(), String> {
        let program = load_for(source_path, target)?;
        crate::timings::measure("check", || crate::diagnostics::refuse_errors(&program))?;
        compile_program(&program, target, out_path, release, false)
    }

    fn load_for(source_path: &Path, target: BuildTarget) -> Result<Program, String> {
        let resolver = loader::PolicyResolver(loader::LinkPolicy::for_target(target));
        crate::timings::measure("load and parse", || {
            loader::load(&source_path.display().to_string(), &resolver)
        })
    }

    pub(crate) fn compile_file_traced(
        source_path: &Path,
        target: BuildTarget,
        out_path: &Path,
        release: bool,
        tracing: bool,
    ) -> Result<(), String> {
        let program = load_for(source_path, target)?;
        compile_program(&program, target, out_path, release, tracing)
    }

    /// The program `code run` starts: `source_path` built into
    /// a native executable, from the shared cache when this program was
    /// built before. `None` when it cannot be built here — it does not load,
    /// or the compiler refuses it, or there is no linker — and the caller
    /// interprets it instead, so whatever the interpreter says about it is
    /// what the person sees.
    ///
    /// A small program is built optimised at once: that costs tens of
    /// milliseconds. A large one (an app of many files: one to two seconds
    /// optimised) is built quickly (`-O0`, a quarter of that) and started,
    /// and its optimised build is made in the background by `code` itself
    /// (`build_optimised_run`) for the runs after.
    ///
    /// With `checked`, a program that can be proven wrong is not built, and
    /// the interpreter is what refuses it. A cached program was checked when
    /// it was built, so a warm run pays nothing; one built without the check
    /// is cached apart, and never answers a run that asks for it.
    pub fn run_executable(source_path: &Path, checked: bool) -> Option<PathBuf> {
        let compiler = crate::run_cache::current_exe()?;
        if let Some(hit) = crate::run_cache::lookup(source_path, true, checked, &compiler) {
            return Some(hit.executable);
        }
        if let Some(hit) = crate::run_cache::lookup(source_path, false, checked, &compiler) {
            crate::run_cache::spawn_optimised_build(
                &compiler,
                source_path,
                checked,
                &hit.optimised_name,
            );
            return Some(hit.executable);
        }
        let run = RunBuild::load(source_path, checked)?;
        if checked && crate::diagnostics::refuse_errors(&run.program).is_err() {
            return None;
        }
        if let Some(hit) = run.cached(true) {
            return Some(hit);
        }
        if run.source_len <= SMALL_PROGRAM {
            return run.build(true);
        }
        let quick = run.cached(false).or_else(|| run.build(false))?;
        crate::run_cache::spawn_optimised_build(&compiler, source_path, checked, &run.name(true));
        Some(quick)
    }

    /// The optimised build of `source_path` for `code run`, into the cache
    /// — what the background process `run_executable` starts does. The source
    /// may have changed since, so it is checked again.
    pub fn build_optimised_run(source_path: &Path, checked: bool) {
        if let Some(run) = RunBuild::load(source_path, checked) {
            if !checked || crate::diagnostics::refuse_errors(&run.program).is_ok() {
                let _ = run.build(true);
            }
            let _ = fs::remove_file(crate::run_cache::building_marker(&run.name(true)));
        }
    }

    /// Sources up to this many bytes are built optimised before the first
    /// run: about 500 lines, a quarter of a second at most.
    const SMALL_PROGRAM: usize = 20_000;

    struct RunBuild {
        program: Program,
        shape: String,
        stamp: String,
        inputs: crate::run_cache::Inputs,
        source_len: usize,
        checked: bool,
    }

    impl RunBuild {
        /// The key is everything the executable is made of: this compiler,
        /// the whole loaded program (every linked file's source, as the
        /// loader resolved it), and the snapshot of source/module files,
        /// locks, resolution candidates, and the compiler itself.
        fn load(source_path: &Path, checked: bool) -> Option<RunBuild> {
            let resolver = crate::run_inputs::Resolver::new(source_path)?;
            let program = loader::load(&source_path.display().to_string(), &resolver).ok()?;
            let inputs = resolver.finish()?;
            let mut source_len = program.origin.as_ref().map_or(0, |o| o.source.len());
            walk(&program.statements, &mut source_len);
            let stamp = inputs.key()?;
            let shape = format!("{program:?}");
            Some(RunBuild {
                program,
                shape,
                stamp,
                inputs,
                source_len,
                checked,
            })
        }

        fn name(&self, optimised: bool) -> String {
            let tier: &[u8] = if optimised {
                b"run exe -O2"
            } else {
                b"run exe -O0"
            };
            let key = crate::cache::key(&[
                env!("CARGO_PKG_VERSION").as_bytes(),
                tier,
                std::env::consts::ARCH.as_bytes(),
                std::env::consts::OS.as_bytes(),
                self.shape.as_bytes(),
                self.stamp.as_bytes(),
                crate::run_cache::check_mark(self.checked),
            ]);
            // Windows starts only a program whose name says it is one.
            format!("{key}{}", std::env::consts::EXE_SUFFIX)
        }

        fn cached(&self, optimised: bool) -> Option<PathBuf> {
            if !self.inputs.matches() {
                return None;
            }
            let name = self.name(optimised);
            let hit = crate::cache::get("run", &name)?;
            crate::run_cache::remember(
                &self.inputs,
                optimised,
                self.checked,
                &name,
                &self.name(true),
            );
            Some(hit)
        }

        fn build(&self, optimised: bool) -> Option<PathBuf> {
            let name = self.name(optimised);
            let scratch = scratch_dir().ok()?;
            let built = scratch.join(format!("program{}", std::env::consts::EXE_SUFFIX));
            let made = compile_program(&self.program, BuildTarget::Exe, &built, optimised, false);
            let kept = made.ok().and_then(|()| {
                if !self.inputs.matches() {
                    return None;
                }
                crate::cache::put("run", &name, &built);
                crate::run_cache::remember(
                    &self.inputs,
                    optimised,
                    self.checked,
                    &name,
                    &self.name(true),
                );
                crate::cache::trim();
                crate::cache::get("run", &name)
            });
            let _ = fs::remove_dir_all(&scratch);
            kept
        }
    }

    /// The length of every linked file's source, linked files included.
    fn walk(statements: &[Stmt], source_len: &mut usize) {
        for statement in statements {
            if let Stmt::Import { body, origin, .. } = statement {
                *source_len += origin.source.len();
                walk(body, source_len);
            }
        }
    }

    fn compile_program(
        program: &Program,
        target: BuildTarget,
        out_path: &Path,
        release: bool,
        tracing: bool,
    ) -> Result<(), String> {
        // What another program links says what it takes and answers.
        #[cfg(feature = "install")]
        let manifest = match target {
            BuildTarget::Shared | BuildTarget::Static => {
                let shared = matches!(target, BuildTarget::Shared);
                Some(crate::contract::manifest(program, out_path, shared)?)
            }
            _ => None,
        };
        let scratch = scratch_dir()?;
        let obj_path = scratch.join("program.o");

        // Every path below is inside `scratch`, so the whole directory can be
        // removed as one on the way out, on success and failure alike.
        let result = (|| {
            // One object, or one per part of a large program,
            // in the order they link.
            let objects =
                codegen::compile_to_object_traced(program, target, &obj_path, release, tracing)?;
            let mut inputs: Vec<&Path> = objects.iter().map(PathBuf::as_path).collect();

            // `Static` never links against the C runtime — there is no link
            // step beyond archiving the object.
            let wasm = target == BuildTarget::Wasm;
            let runtime_obj = if matches!(target, BuildTarget::Static) {
                None
            } else {
                Some(runtime_object(target, &scratch)?)
            };

            // Every `.a` static module `link`ed in this program (see
            // `ast::NativeFormat::Static`) — appended after the runtime object
            // so its unresolved `code_number`/etc. references are satisfied
            // by that plain (non-archive) object regardless of `.a`-vs-.o
            // ordering quirks, while `obj_path`'s own references to
            // `<prefix>_code_module_dispatch` pull the archive member in.
            let mut static_modules: Vec<&str> = Vec::new();
            let mut prefixes: Vec<(&str, &str)> = Vec::new();
            for stmt in program.native_links() {
                if let Stmt::ImportNative {
                    path,
                    alias,
                    format:
                        NativeFormat::Static {
                            prefix,
                            has_instances,
                            stateless,
                            ..
                        },
                    ..
                } = stmt
                {
                    // One archive under two names is one module's statics
                    // in one binary: the second alias's `Config` would change
                    // the first's. Linked dynamically each name gets its own
                    // copy; linked in, only an instance per alias (code_abi.h
                    // item 13) or a module that keeps no state (item 12)
                    // keeps them apart. A browser build keeps
                    // today's behaviour: its archives declare neither.
                    if !wasm
                        && !has_instances
                        && !stateless
                        && static_modules.contains(&path.as_str())
                    {
                        return Err(format!(
                            "cannot link '{path}' as '{alias}' too: it is already linked under \
                             another name, and linked into the program both names would share \
                             one module's settings. It offers no instance per link \
                             (code_module_instance_new) and does not declare that it keeps no \
                             state (code_module_stateless) — link it once, or as a .so"
                        ));
                    }
                    // Two *different* archives answering to the same prefix
                    // define the same symbols, and one would win silently.
                    // The linker used to catch that on its own; a wasm link
                    // no longer lets it (see `link_wasm`), so the check
                    // belongs here, where it can name both files. The same
                    // archive linked twice under two names is one archive
                    // and not a clash.
                    if let Some((other, _)) = prefixes
                        .iter()
                        .find(|(other, p)| p == &prefix.as_str() && *other != path.as_str())
                    {
                        return Err(format!(
                            "cannot link '{path}' beside '{other}': both name their exports \
                             '{prefix}_code_module_*', so one would quietly replace the other \
                             — a .a module's prefix must be unique among the archives one \
                             program links (see code_abi.h's \".a static modules\" section)"
                        ));
                    }
                    prefixes.push((path.as_str(), prefix.as_str()));
                    if !static_modules.contains(&path.as_str()) {
                        if wasm {
                            refuse_module_that_asks_for_a_removed_page_half(path, prefix)?;
                        }
                        static_modules.push(path.as_str());
                    }
                }
            }

            // Unused by `Static`, which only archives.
            let runtime_obj = runtime_obj.unwrap_or_default();
            let runtime_obj = runtime_obj.as_path();
            if wasm {
                crate::timings::measure("link", || {
                    link_wasm(&objects, runtime_obj, &static_modules, out_path)
                })?;
                if let Err(error) = validate_wasm_function_locals(out_path) {
                    // Do not leave an artifact that the browser cannot load.
                    let _ = fs::remove_file(out_path);
                    return Err(error);
                }
                return write_web_host(out_path, &prefixes, !release);
            }

            match target {
                BuildTarget::Exe => crate::timings::measure("link", || {
                    inputs.push(runtime_obj);
                    link_by_name(out_path, false, |at| cc_link(&inputs, &static_modules, at))
                }),
                BuildTarget::Shared => crate::timings::measure("link", || {
                    inputs.push(runtime_obj);
                    link_by_name(out_path, true, |at| {
                        cc_link_shared(&inputs, &static_modules, at)
                    })
                }),
                BuildTarget::Static => {
                    crate::timings::measure("archive", || ar_archive(&objects, out_path))
                }
                // Refused earlier, in `compile_to_object` — unreachable.
                BuildTarget::Wasm => unreachable!("wasm refused before codegen"),
            }
        })();

        let _ = fs::remove_dir_all(&scratch);
        #[cfg(feature = "install")]
        if let (Ok(()), Some((path, text))) = (&result, manifest) {
            fs::write(&path, text).map_err(|e| {
                format!(
                    "cannot write the module's manifest '{}': {e}",
                    path.display()
                )
            })?;
        }
        result
    }

    /// The system libraries each static module archive says it needs at the
    /// final link: `<archive>.libs` beside it, one linker flag per line, as
    /// `scripts/build-module-static.sh` writes. An archive
    /// without one needs nothing beyond what every program links.
    fn static_module_libs(static_modules: &[&str]) -> Vec<String> {
        let mut flags: Vec<String> = Vec::new();
        for archive in static_modules {
            let Ok(text) = fs::read_to_string(format!("{archive}.libs")) else {
                continue;
            };
            for flag in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                if !flags.iter().any(|f| f == flag) {
                    flags.push(flag.to_string());
                }
            }
        }
        flags
    }

    /// Links to `out_path` through `link`. On macOS the linker writes the
    /// file's name into it — an executable's ad-hoc signature is named after
    /// it, and a library's install name is its path — so the same program
    /// would come out different for every place and name it is built to.
    /// There it is linked under one fixed name (a library under its own file
    /// name, its install name `@rpath/<name>`) in a directory of its own
    /// beside `out_path`, then moved into place.
    fn link_by_name(
        out_path: &Path,
        shared: bool,
        link: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return link(out_path);
        }
        let parent = out_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        // One directory per link, not per process: builds run on several
        // threads at once share the pid.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = parent.join(format!(
            ".code-link-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let name = if shared {
            out_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "library.so".to_string())
        } else {
            "program".to_string()
        };
        let at = dir.join(&name);
        let linked = link(&at).and_then(|()| {
            fs::rename(&at, out_path)
                .or_else(|_| fs::copy(&at, out_path).map(|_| ()))
                .map_err(|e| format!("move {} into place: {e}", out_path.display()))
        });
        let _ = fs::remove_dir_all(&dir);
        linked
    }

    /// One of Visual C++'s tools (`link.exe`, `lib.exe`), found where Visual
    /// Studio or its Build Tools put it, with the environment it needs to
    /// find Windows' and the C library's own libraries — what a "Developer
    /// Command Prompt" would set, without one.
    #[cfg(windows)]
    fn msvc_tool(name: &str) -> Result<Command, String> {
        let target = format!("{}-pc-windows-msvc", std::env::consts::ARCH);
        cc::windows_registry::find_tool(&target, name)
            .map(|tool| tool.to_command())
            .ok_or_else(|| {
                format!(
                    "cannot find {name}: `code build` on Windows links with Visual C++ — \
                     install Visual Studio's Build Tools with \"Desktop development with C++\""
                )
            })
    }

    /// What every Windows link takes: the C library, linked in statically,
    /// and the system's import libraries. Beyond `kernel32.lib` the runtime
    /// needs none; they are what Rust's standard library inside a `.a`
    /// module needs (`--print native-static-libs`), and an import library
    /// nothing refers to adds nothing. `synchronization.lib` holds
    /// `WaitOnAddress`, which the standard library's locks call by import
    /// on ARM64.
    #[cfg(windows)]
    const WINDOWS_LIBS: &[&str] = &[
        "libcmt.lib",
        "oldnames.lib",
        "kernel32.lib",
        "advapi32.lib",
        "ntdll.lib",
        "userenv.lib",
        "ws2_32.lib",
        "dbghelp.lib",
        "synchronization.lib",
    ];

    /// Links a standalone executable with Visual C++'s `link.exe`: the
    /// program object, the embedded runtime and the C library linked in
    /// statically, so the program needs nothing installed where it runs.
    /// `/Brepro` leaves the time out, so a program builds the same twice.
    #[cfg(windows)]
    fn cc_link(
        obj_paths: &[&Path],
        static_modules: &[&str],
        out_path: &Path,
    ) -> Result<(), String> {
        run_command(
            msvc_tool("link.exe")?
                .arg("/NOLOGO")
                .arg("/Brepro")
                .arg("/SUBSYSTEM:CONSOLE")
                .arg("/OPT:REF")
                .args(obj_paths)
                .args(static_modules)
                .args(static_module_libs(static_modules))
                .args(WINDOWS_LIBS)
                .arg(format!("/OUT:{}", out_path.display())),
            "link.exe",
        )
    }

    /// Links a standalone executable: the program object plus the embedded
    /// C runtime, any statically `link`ed modules, and the usual system
    /// libraries.
    #[cfg(not(windows))]
    fn cc_link(
        obj_paths: &[&Path],
        static_modules: &[&str],
        out_path: &Path,
    ) -> Result<(), String> {
        run_command(
            Command::new("cc")
                .args(obj_paths)
                .args(static_modules)
                .args(static_module_libs(static_modules))
                // A module archive carries its whole standard library
                // (`scripts/build-module-static.sh`); what the program does
                // not reach is dropped here instead of shipped. Apple's
                // linker spells it `-dead_strip`.
                .arg(if cfg!(target_os = "macos") {
                    "-Wl,-dead_strip"
                } else {
                    "-Wl,--gc-sections"
                })
                .arg("-lm")
                .arg("-ldl")
                // The runtime locks each module's inbound ring, because a
                // module may push from a thread of its own (see
                // `runtime.c`'s "Inbound" section). Glibc 2.34 and later put
                // the mutex calls in libc itself, so this is a no-op there;
                // it is what makes an older one link.
                .arg("-pthread")
                .arg("-o")
                .arg(out_path),
            "cc",
        )
    }

    /// What a host looks up in a module that the runtime itself defines —
    /// the module-ABI entry points, and `code_release`, with which the host
    /// frees a value the module answered: a DLL exports them by name
    /// (`/EXPORT`), and codegen marks the program's own
    /// (`codegen::export_from_dll`).
    #[cfg(windows)]
    const RUNTIME_EXPORTS: &[&str] = &[
        "code_release",
        "code_module_set_host",
        "code_module_set_base",
        "code_module_opened_from",
        "code_module_use",
        "code_module_flows",
        "code_module_flows_take",
        "code_module_flows_quiet",
    ];

    /// A library with Visual C++'s `link.exe`: the same inputs as `cc_link`
    /// as a DLL. Windows exports from a DLL only what is marked for it, so
    /// the program's internals stay its own. No import library: a host
    /// loads it by name.
    #[cfg(windows)]
    fn cc_link_shared(
        obj_paths: &[&Path],
        static_modules: &[&str],
        out_path: &Path,
    ) -> Result<(), String> {
        run_command(
            msvc_tool("link.exe")?
                .arg("/NOLOGO")
                .arg("/Brepro")
                .arg("/DLL")
                .arg("/NOIMPLIB")
                .arg("/NOEXP")
                .arg("/OPT:REF")
                .args(obj_paths)
                .args(static_modules)
                .args(static_module_libs(static_modules))
                .args(WINDOWS_LIBS)
                .args(RUNTIME_EXPORTS.iter().map(|name| format!("/EXPORT:{name}")))
                .arg(format!("/OUT:{}", out_path.display())),
            "link.exe",
        )
    }

    /// Links a shared library: the same inputs as `cc_link` under
    /// `-shared`. Statically `link`ed modules come along too — a `.a`
    /// whose members are position-independent links into a `.so` exactly
    /// as it does into an executable (and one that isn't produces the
    /// ordinary linker relocation error, which names the offending
    /// member). `-fPIC` is passed for clarity even though codegen already
    /// emits PIC objects: it documents intent and guards against a future
    /// codegen change silently producing a non-loadable library.
    #[cfg(not(windows))]
    fn cc_link_shared(
        obj_paths: &[&Path],
        static_modules: &[&str],
        out_path: &Path,
    ) -> Result<(), String> {
        run_command(
            Command::new("cc")
                .arg("-shared")
                .arg("-fPIC")
                .args(install_name(out_path))
                .args(obj_paths)
                .args(static_modules)
                .args(static_module_libs(static_modules))
                .arg("-lm")
                .arg("-ldl")
                // See `cc_link`.
                .arg("-pthread")
                .arg("-o")
                .arg(out_path),
            "cc",
        )
    }

    /// A macOS library's install name: `@rpath/<file name>`, not the path it
    /// was linked at (see `link_by_name`). Nothing elsewhere.
    fn install_name(out_path: &Path) -> Vec<String> {
        match out_path.file_name() {
            Some(name) if cfg!(target_os = "macos") => {
                vec![format!(
                    "-Wl,-install_name,@rpath/{}",
                    name.to_string_lossy()
                )]
            }
            _ => Vec::new(),
        }
    }

    /// Archives the program object into a static library with Visual C++'s
    /// `lib.exe`. No runtime, no system libraries — consumers of the archive
    /// supply their own.
    ///
    /// `lib.exe` names each member by the path it was given, so it is run
    /// beside the objects and given their names alone, as `ar` keeps them.
    #[cfg(windows)]
    fn ar_archive(objects: &[PathBuf], out_path: &Path) -> Result<(), String> {
        let out_path = std::path::absolute(out_path)
            .map_err(|e| format!("cannot place {}: {e}", out_path.display()))?;
        let beside = objects
            .first()
            .and_then(|o| o.parent())
            .unwrap_or(Path::new("."));
        let names = objects.iter().map(|o| o.strip_prefix(beside).unwrap_or(o));
        run_command(
            msvc_tool("lib.exe")?
                .current_dir(beside)
                .arg("/NOLOGO")
                .arg("/Brepro")
                .args(names)
                .arg(format!("/OUT:{}", out_path.display())),
            "lib.exe",
        )
    }

    /// Archives the program object into a static library: as above, with
    /// `ar`.
    #[cfg(not(windows))]
    fn ar_archive(objects: &[PathBuf], out_path: &Path) -> Result<(), String> {
        run_command(
            // Apple's ar stamps each member with its time unless told not
            // to; GNU ar is deterministic already.
            Command::new("ar")
                .env("ZERO_AR_DATE", "1")
                .arg("rcs")
                .arg(out_path)
                .args(objects),
            "ar",
        )
    }

    /// The runtime object a build links, as a file: the one embedded in this
    /// binary (`build.rs`), written into the build's scratch directory; or,
    /// when none is embedded for this target, one compiled once and kept in
    /// the shared cache (`~/.cache/code/runtime/`), keyed by everything that
    /// makes it — the runtime's sources, the flags, the target and this
    /// compiler's version — so a cached object is never one of the wrong
    /// make.
    fn runtime_object(target: BuildTarget, scratch: &Path) -> Result<PathBuf, String> {
        let wasm = target == BuildTarget::Wasm;
        let (embedded, flags, kind) = match target {
            BuildTarget::Wasm => (RUNTIME_WASM_O, WASM_RUNTIME_FLAGS, "wasm32"),
            BuildTarget::Shared => (RUNTIME_SHARED_O, SHARED_RUNTIME_FLAGS, "shared"),
            _ => (RUNTIME_EXE_O, EXE_RUNTIME_FLAGS, "exe"),
        };
        // `CODE_RUNTIME_FROM_SOURCE=1` takes the fallback even when an object
        // is embedded — for tests of the fallback, and for someone changing
        // `runtime.c` with a `code` built before the change.
        let from_source =
            std::env::var("CODE_RUNTIME_FROM_SOURCE").is_ok_and(|v| !v.is_empty() && v != "0");
        if !embedded.is_empty() && !from_source {
            let path = scratch.join("runtime.o");
            fs::write(&path, embedded).map_err(|e| format!("write runtime.o: {e}"))?;
            return Ok(path);
        }
        let key = runtime_key(wasm, flags);
        let name = format!("{key:016x}-{kind}.o");
        let built = scratch.join("runtime.o");
        // Copied out, so a build trimming the cache meanwhile cannot take it
        // from under this one's link.
        if let Some(path) = crate::cache::get("runtime", &name) {
            if fs::copy(&path, &built).is_ok() {
                return Ok(built);
            }
        }
        crate::timings::measure("runtime compile", || {
            compile_runtime(wasm, flags, scratch, &built)
        })?;
        // Kept for next time; a build that cannot write the cache still has
        // the object it just made.
        crate::cache::put("runtime", &name, &built);
        Ok(built)
    }

    /// Compiles `runtime.c` with `flags` (`EXE_`/`SHARED_RUNTIME_FLAGS` with `cc`,
    /// `WASM_RUNTIME_FLAGS` with `clang`) into `obj`.
    fn compile_runtime(
        wasm: bool,
        flags: &[&str],
        scratch: &Path,
        obj: &Path,
    ) -> Result<(), String> {
        let runtime_c = scratch.join("runtime.c");
        fs::write(&runtime_c, RUNTIME_C).map_err(|e| format!("write runtime.c: {e}"))?;
        fs::write(scratch.join("code_abi.h"), CODE_ABI_H)
            .map_err(|e| format!("write code_abi.h: {e}"))?;
        let mut command = Command::new(if wasm || cfg!(windows) { "clang" } else { "cc" });
        command.args(flags);
        if wasm {
            let shim = scratch.join("wasm_shim.h");
            fs::write(&shim, WASM_SHIM_H).map_err(|e| format!("write wasm_shim.h: {e}"))?;
            command.arg("-include").arg(shim);
        }
        command
            .arg("-I")
            .arg(scratch)
            .arg("-c")
            .arg(&runtime_c)
            .arg("-o")
            .arg(obj);
        run_command(
            &mut command,
            if wasm {
                "clang (wasm runtime)"
            } else {
                "cc (runtime)"
            },
        )
    }

    /// What a cached runtime object is keyed by. `DefaultHasher` is stable
    /// within one build of `code`, and `code`'s version is part of the key,
    /// so a different `code` never reads another's object.
    fn runtime_key(wasm: bool, flags: &[&str]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (
            env!("CARGO_PKG_VERSION"),
            RUNTIME_C,
            CODE_ABI_H,
            WASM_SHIM_H,
            flags,
            wasm,
        )
            .hash(&mut hasher);
        hasher.finish()
    }

    /// Links the one `.wasm`: the program, the runtime, and every `.a`
    /// module the program linked — all of it in a single module, with
    /// nothing left to load.
    /// Writes `host.mjs` beside the module just built.
    ///
    /// A `.wasm` cannot reach a page on its own: every browser module leaves
    /// a function undefined for the page to fill in, and so does the language
    /// itself, which has no operating system to ask for a clock. This is
    /// those functions. Emitting it here rather than making it something to
    /// install is what keeps the two halves the same age — nothing fetches
    /// it, nothing pins it, and it cannot drift from the runtime it answers.
    ///
    /// Overwritten every build, and named the same every time so a page's
    /// `import` never has to change. It is output, not source: a project
    /// ignores it the way it ignores the `.wasm` beside it.
    fn write_web_host(out_path: &Path, linked: &[(&str, &str)], debug: bool) -> Result<(), String> {
        let prefixes: Vec<&str> = linked.iter().map(|(_, prefix)| *prefix).collect();
        let beside = out_path.parent().unwrap_or(Path::new("."));
        let host = beside.join("host.mjs");
        fs::write(
            &host,
            web_host_source(&prefixes).replace(
                "false; //__CODE_WEB_DEBUG__",
                if debug {
                    "true; //__CODE_WEB_DEBUG__"
                } else {
                    "false; //__CODE_WEB_DEBUG__"
                },
            ),
        )
        .map_err(|e| format!("write {}: {e}", host.display()))
    }

    /// The page's half for a program that linked `prefixes`.
    ///
    /// Only the halves of the modules actually linked. An extra import is
    /// harmless — a module fails to instantiate for one it *needs* and does
    /// not have, never for one it was handed anyway — so this is not about
    /// correctness but about an application not carrying the browser half of
    /// a module it never mentioned.
    ///
    /// A prefix with no half is simply not one of these modules: every `.a` a
    /// wasm program links comes through here, and most of them have nothing
    /// to say to a page.
    pub fn web_host_source(prefixes: &[&str]) -> String {
        let parts: Vec<&str> = prefixes
            .iter()
            .filter_map(|prefix| {
                WEB_MODULE_PARTS
                    .iter()
                    .find(|(name, _)| name == prefix)
                    .map(|(_, js)| *js)
            })
            .collect();
        WEB_RUNTIME_JS.replace(WEB_PARTS_MARK, &parts.join(",\n"))
    }

    fn link_wasm(
        objects: &[PathBuf],
        runtime_obj_path: &Path,
        static_modules: &[&str],
        out_path: &Path,
    ) -> Result<(), String> {
        let mut linker = Command::new("wasm-ld");
        if linker.output().is_err() {
            let sysroot = Command::new("rustc")
                .args(["--print", "sysroot"])
                .output()
                .map_err(|e| format!("failed to find wasm linker: {e}"))?;
            if !sysroot.status.success() {
                return Err("failed to find wasm linker: rustc --print sysroot failed".to_string());
            }
            let host = Command::new("rustc")
                .args(["-vV"])
                .output()
                .map_err(|e| format!("failed to find wasm linker host: {e}"))?;
            let host = String::from_utf8_lossy(&host.stdout)
                .lines()
                .find_map(|line| line.strip_prefix("host: "))
                .map(str::to_owned)
                .ok_or_else(|| "failed to find wasm linker host triple".to_string())?;
            let rust_lld = PathBuf::from(String::from_utf8_lossy(&sysroot.stdout).trim())
                .join("lib/rustlib")
                .join(host)
                .join("bin/rust-lld");
            if !rust_lld.is_file() {
                return Err(
                    "no wasm linker found — install lld, or use a rustup-managed toolchain"
                        .to_string(),
                );
            }
            linker = Command::new(rust_lld);
            linker.arg("-flavor").arg("wasm");
        }
        run_command(
            linker
                .arg("--no-entry")
                // Handler temporaries live on the linear-memory stack. LLD
                // defaults to 64 KiB, which ordinary nested render handlers
                // exhaust. Keep the stack below data so overflow traps instead
                // of overwriting globals and the runtime heap.
                .arg("-z")
                .arg(format!("stack-size={}", codegen::WASM_STACK_BYTES))
                .arg("--stack-first")
                .arg("--export=main")
                // How a page calls back in. A program that draws nothing
                // never fires anything, so exporting these costs a few table
                // entries and nothing else.
                .arg("--export=code_web_instance")
                .arg("--export=code_web_asker")
                .arg("--export=code_event_fire")
                .arg("--export=code_event_fire_to")
                .arg("--export=code_event_ask")
                .arg("--export=code_tell_failures")
                .arg("--export=code_event_text")
                .arg("--export=code_event_text_capacity")
                .arg("--export=code_event_text_reserve")
                .arg("--export=code_web_answer_reserve")
                .arg("--export=code_web_answer_capacity")
                // The page asks for questions in binary (`code_web_wire`).
                .arg("--export=code_web_wire")
                .arg("--export-memory")
                .arg("--allow-undefined")
                // A wasm module is something a browser downloads, and the
                // debug information a Rust module archive carries is most of
                // the file: 624 KB of one measured module was 25 KB of code
                // and the rest DWARF. Stripped here rather than left to the
                // person deploying it, who would have to know it was there.
                .arg("--strip-debug")
                // Rust puts its panic handler and unwinding personality in
                // every archive it produces, so any two Rust modules in one
                // program define them twice — a `no_std` one and a `std` one
                // above all, which is exactly what a web application links.
                // Nothing can be done about it from inside a module: a
                // `staticlib` must carry a panic handler, and the program
                // that links them is not Rust and has none to offer. Either
                // definition does the same thing, so the duplicate is
                // allowed rather than fatal. What this would otherwise have
                // caught — two modules sharing a prefix — is caught above by
                // name, with a better error than the linker's.
                .arg("--allow-multiple-definition")
                .args(objects)
                .arg(runtime_obj_path)
                .args(static_modules)
                .arg("-o")
                .arg(out_path),
            "wasm linker",
        )
    }

    /// Refuses a linked module that exceeds the browser-portable per-function
    /// local limit. `wasm-ld` accepts such a module, so this must run on the
    /// final artifact rather than on the LLVM object that precedes it.
    fn validate_wasm_function_locals(path: &Path) -> Result<(), String> {
        let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        validate_wasm_function_locals_bytes(&bytes)
            .map_err(|e| format!("{} is not browser-loadable: {e}", path.display()))
    }

    fn validate_wasm_function_locals_bytes(bytes: &[u8]) -> Result<(), String> {
        use wasmparser::{KnownCustom, Name, Parser, Payload, TypeRef};

        let mut parameter_counts = Vec::<u64>::new();
        let mut imported_functions = 0u32;
        let mut defined_types = Vec::<u32>::new();
        let mut body_index = 0usize;
        let mut function_names = BTreeMap::<u32, String>::new();
        let mut violations = Vec::<(u32, u64)>::new();

        for payload in Parser::new(0).parse_all(bytes) {
            match payload.map_err(|e| format!("could not inspect linked wasm: {e}"))? {
                Payload::TypeSection(types) => {
                    for ty in types.into_iter_err_on_gc_types() {
                        let ty = ty.map_err(|e| format!("could not inspect wasm types: {e}"))?;
                        parameter_counts.push(ty.params().len() as u64);
                    }
                }
                Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        let import =
                            import.map_err(|e| format!("could not inspect wasm imports: {e}"))?;
                        if matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                            imported_functions =
                                imported_functions.checked_add(1).ok_or_else(|| {
                                    "wasm contains too many imported functions".to_string()
                                })?;
                        }
                    }
                }
                Payload::FunctionSection(functions) => {
                    for type_index in functions {
                        defined_types.push(type_index.map_err(|e| {
                            format!("could not inspect wasm function signatures: {e}")
                        })?);
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let type_index = *defined_types.get(body_index).ok_or_else(|| {
                        "wasm code section has more bodies than its function section".to_string()
                    })? as usize;
                    let mut total = *parameter_counts.get(type_index).ok_or_else(|| {
                        format!("wasm function refers to missing type {type_index}")
                    })?;
                    let locals = body
                        .get_locals_reader()
                        .map_err(|e| format!("could not inspect wasm locals: {e}"))?;
                    for local in locals {
                        let (count, _) =
                            local.map_err(|e| format!("could not inspect wasm locals: {e}"))?;
                        total = total
                            .checked_add(u64::from(count))
                            .ok_or_else(|| "wasm local count overflowed".to_string())?;
                    }
                    if total > WASM_MAX_FUNCTION_LOCALS {
                        violations.push((imported_functions + body_index as u32, total));
                    }
                    body_index += 1;
                }
                Payload::CustomSection(section) => {
                    if let KnownCustom::Name(names) = section.as_known() {
                        for name in names {
                            let name =
                                name.map_err(|e| format!("could not inspect wasm names: {e}"))?;
                            if let Name::Function(map) = name {
                                for naming in map {
                                    let naming = naming.map_err(|e| {
                                        format!("could not inspect wasm function names: {e}")
                                    })?;
                                    function_names.insert(naming.index, naming.name.to_string());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if body_index != defined_types.len() {
            return Err(format!(
                "wasm function section declares {} bodies but code section contains {body_index}",
                defined_types.len()
            ));
        }

        if let Some((index, count)) = violations.first() {
            let named = function_names
                .get(index)
                .map(|name| format!(" ('{name}')"))
                .unwrap_or_default();
            return Err(format!(
                "function #{index}{named} declares {count} parameters and locals; the browser \
                 limit is {WASM_MAX_FUNCTION_LOCALS}. The compiler should reduce temporary \
                 lifetimes or optimize this function before it is shipped"
            ));
        }

        Ok(())
    }

    /// Runs a linker/archiver and reports a failed status or spawn error as
    /// itself, naming the tool — a missing `ar` should read as "failed to
    /// run ar", not as some downstream mystery.
    fn run_command(cmd: &mut Command, tool: &str) -> Result<(), String> {
        let read = in_a_file(cmd, LONGEST_COMMAND)
            .map_err(|e| format!("failed to write what {tool} is to do: {e}"))?;
        let status = match &read {
            Some((short, _)) => Command::new(cmd.get_program())
                .args(short)
                .envs(cmd.get_envs().filter_map(|(name, to)| Some((name, to?))))
                .current_dir(cmd.get_current_dir().unwrap_or(Path::new(".")))
                .status(),
            None => cmd.status(),
        };
        if let Some((_, file)) = &read {
            let _ = fs::remove_file(file);
        }
        let status = status.map_err(|e| format!("failed to run {tool}: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{tool} failed with {status}"))
        }
    }

    /// How long a command may be, in characters. Windows starts none of more
    /// than 32,767, and a large program is linked from hundreds of objects.
    const LONGEST_COMMAND: usize = if cfg!(windows) { 30_000 } else { usize::MAX };

    /// What to run `cmd` with instead when it is longer than `longest`: its
    /// arguments in a file, which every linker and archiver on Windows reads
    /// for `@file`. In UTF-16, the one form all of them take any name in.
    fn in_a_file(
        cmd: &Command,
        longest: usize,
    ) -> std::io::Result<Option<(Vec<OsString>, PathBuf)>> {
        let args: Vec<_> = cmd.get_args().collect();
        if args.iter().map(|arg| arg.len() + 3).sum::<usize>() <= longest {
            return Ok(None);
        }
        // `rust-lld` asks which linker it is to be before it reads a file.
        let own = match args.first() {
            Some(first) if *first == "-flavor" => 2,
            _ => 0,
        };
        let mut text = String::from('\u{feff}');
        for arg in &args[own..] {
            text.push_str(&format!("\"{}\"\n", arg.to_string_lossy()));
        }
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        static WRITTEN: AtomicUsize = AtomicUsize::new(0);
        let nth = WRITTEN.fetch_add(1, Ordering::Relaxed);
        let name = format!("code-link-{}-{nth}.rsp", std::process::id());
        let file = std::env::temp_dir().join(name);
        fs::write(&file, bytes)?;
        let mut at = OsString::from("@");
        at.push(&file);
        let mut short: Vec<OsString> = args[..own].iter().map(OsString::from).collect();
        short.push(at);
        Ok(Some((short, file)))
    }

    #[cfg(test)]
    mod tests {
        use super::{in_a_file, validate_wasm_function_locals_bytes, WASM_MAX_FUNCTION_LOCALS};
        use std::process::Command;

        #[test]
        fn a_command_too_long_to_start_is_handed_over_in_a_file() {
            let mut command = Command::new("rust-lld");
            command.args(["-flavor", "wasm", "--no-entry", "C:/a b/ç.o"]);
            assert!(in_a_file(&command, 100).unwrap().is_none());
            let (short, file) = in_a_file(&command, 20).unwrap().expect("a file");
            assert_eq!(short[..2], ["-flavor", "wasm"]);
            assert_eq!(short[2].to_string_lossy(), format!("@{}", file.display()));
            let bytes = std::fs::read(&file).unwrap();
            std::fs::remove_file(&file).unwrap();
            let (pairs, _) = bytes.as_chunks::<2>();
            let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
            let text = String::from_utf16(&units).unwrap();
            assert_eq!(text, "\u{feff}\"--no-entry\"\n\"C:/a b/ç.o\"\n");
        }

        fn push_u32(mut value: u32, out: &mut Vec<u8>) {
            loop {
                let byte = (value & 0x7f) as u8;
                value >>= 7;
                out.push(if value == 0 { byte } else { byte | 0x80 });
                if value == 0 {
                    return;
                }
            }
        }

        fn push_section(id: u8, contents: &[u8], out: &mut Vec<u8>) {
            out.push(id);
            push_u32(contents.len() as u32, out);
            out.extend_from_slice(contents);
        }

        fn module_with_locals(parameters: u32, locals: u32) -> Vec<u8> {
            let mut module = b"\0asm\x01\0\0\0".to_vec();

            let mut types = vec![1, 0x60];
            push_u32(parameters, &mut types);
            types.extend(std::iter::repeat_n(0x7f, parameters as usize));
            types.push(0);
            push_section(1, &types, &mut module);

            push_section(3, &[1, 0], &mut module);

            let mut body = vec![1];
            push_u32(locals, &mut body);
            body.extend([0x7f, 0x0b]);
            let mut code = vec![1];
            push_u32(body.len() as u32, &mut code);
            code.extend(body);
            push_section(10, &code, &mut module);
            module
        }

        #[test]
        fn wasm_local_validator_counts_parameters_and_locals() {
            let at_limit = module_with_locals(1, WASM_MAX_FUNCTION_LOCALS as u32 - 1);
            validate_wasm_function_locals_bytes(&at_limit).expect("the limit is accepted");

            let over_limit = module_with_locals(2, WASM_MAX_FUNCTION_LOCALS as u32 - 1);
            let error = validate_wasm_function_locals_bytes(&over_limit)
                .expect_err("one local over the browser limit must be rejected");
            assert!(error.contains("function #0"), "{error}");
            assert!(error.contains("50001"), "{error}");
            assert!(error.contains("50000"), "{error}");
        }
    }
}

#[cfg(feature = "llvm")]
pub use codegen::BuildTarget;
#[cfg(feature = "llvm")]
pub use compile::web_host_source;
#[cfg(feature = "llvm")]
pub use compile::{build_optimised_run, run_executable};
#[cfg(feature = "llvm")]
pub use compile::{compile_checked_file, compile_file};
