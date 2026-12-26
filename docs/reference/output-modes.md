# The two output modes

The interpreter (`code run --interpret`) walks the program; `code build`
compiles through LLVM and links a native binary with the system `cc`. The
rule binding them: **every feature must behave identically in both.**

`code run` uses both (ticket 124). It builds the program into the shared
cache (`code cache`) and starts the build. A warm run validates a record of
the entry, linked sources/modules, locks, compiler identity/version, target
and optimisation tier without loading or parsing the program. Changed or
missing inputs take the full loader/build path.
On Unix the driver execs the program, preserving its PID, environment,
standard streams, exit status and signals; it does not wait beside it.
Other platforms retain spawn-and-wait. A small program is built optimised
before its first run, in tens of
milliseconds. A large one (more than about 500 lines with what it links)
starts on a quick `-O0` build while the optimised one is made in the
background for the runs after. Where nothing can be built — no LLVM in this
`code`, no linker, a program the compiler refuses — `code run` interprets,
so what it says about a broken program is what the interpreter says. Under
the tests `CODE_RUN=interpret` (`.cargo/config.toml`), so `code run` there is
the interpreter the fixtures compare with compiled code.

The Linux release contains two files that must stay together: `code`, the
small launcher without LLVM, and `code-driver`, the full CLI/compiler.
Warm ordinary runs exec directly from the launcher; misses and other CLI
commands delegate to the driver. This avoids the LLVM-linked executable's
startup work even on a cache hit. From a workspace source build, use
`target/release/code-launcher` beside `target/release/code` for this layout;
the latter remains the standalone full CLI for existing tools and embedders.
No interpreter or language semantics depend on the launcher.

That is enforced, not aspirational. [`tests/run_language_tests.rs`](../../tests/run_language_tests.rs)
discovers every `tests/*.code` file and runs it through both paths:

- a plain `foo.code` must succeed in both, and the compiled binary must leak
  nothing — it runs with `CODE_CHECK_LEAKS=1`, so the runtime aborts at exit
  if any heap block survives;
- a `fail_foo.code` must fail in both, whether at compile time or at run
  time;
- a `buildonly_foo.code` is the one sanctioned exception — a `.a`-linked
  module, which must fail under `code run` and succeed under `code build`.

The fixtures are the specification. Each asserts its own expected values, so
"what does this construct do" is answered by an executable file rather than
by prose that can drift.

The invariant is written as *behaviour*, but since 2026-08-28 the two modes
agree on their error **text** as well, down to the line, column and caret —
[`tests/message_parity.rs`](../../tests/message_parity.rs) runs failing programs
through both and compares the whole report. That is not politeness: a failed
frame returns an `Exception` whose `message` the program can read (see
[Errors](errors.md)), so two backends wording a failure differently would be a
difference in what a program *computes*.
