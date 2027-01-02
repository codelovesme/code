// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code build --target ...`.
//!
//! The fixture suite (`run_language_tests.rs`) covers *behaviour* under the
//! default `Exe` target; this file covers *container shape*: each target
//! produces the artifact its flag promises, and the artifact is usable —
//! a `.so` the dynamic loader actually accepts, a `.a` holding exactly the
//! program object, and a wasm module that Node can instantiate and run.

#![cfg(feature = "llvm")]

#[path = "support/utility_modules.rs"]
mod utility_modules;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name)
}

/// The four functions a wasm build expects from whatever runs it. Two are the
/// clock and the error sink; the other two are how a number becomes text —
/// the exact expansion of a double and reading one back, which a freestanding
/// build cannot compute for itself and JavaScript answers in one call each
/// (see `src/wasm_shim.h`). Written once here because both wasm tests need
/// the same host.
const WASM_HOST_JS: &str = "\
  const dec = new TextDecoder(), enc = new TextEncoder();\n\
  let memory;\n\
  const env = {\n\
    code_host_error(ptr, len) {\n\
      throw new Error('wasm error: ' + dec.decode(new Uint8Array(memory.buffer, ptr, len)));\n\
    },\n\
    code_host_now() { return Date.now() / 1000; },\n\
    code_host_tz_offset() { return -new Date().getTimezoneOffset(); },\n\
    code_host_number_exact(value, ptr, cap) {\n\
      const b = enc.encode(value.toExponential(40));\n\
      if (b.length >= cap) return -1;\n\
      new Uint8Array(memory.buffer).set(b, ptr);\n\
      return b.length;\n\
    },\n\
    code_host_number_parse(ptr, len) {\n\
      return Number(dec.decode(new Uint8Array(memory.buffer, ptr, len)));\n\
    },\n\
    code_host_number_shortest(value, ptr, cap) {\n\
      const b = enc.encode(value.toExponential().replace(/^-|e.*$|\\./g, ''));\n\
      if (b.length >= cap) return 0;\n\
      new Uint8Array(memory.buffer).set(b, ptr);\n\
      return b.length;\n\
    },\n\
  };\n";

/// One private directory per test; the tag distinguishes tests within this
/// process, the pid distinguishes processes (the same convention as
/// `concurrent_builds.rs`).
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("code-build-target-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

#[test]
fn wasm_text_slice_boundaries_match_the_character_oracle() {
    let dir = temp_dir("text-slice-boundaries");
    let out = dir.join("slices.wasm");
    for release in [false, true] {
        code::compile_file(
            &fixture("stress_string_slice_boundaries.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build text slice boundaries for wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_character_counts_match_grown_unicode_snapshots() {
    let dir = temp_dir("text-character-count");
    let out = dir.join("counts.wasm");
    for release in [false, true] {
        code::compile_file(
            &fixture("stress_string_character_count.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build text character-count regression for wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_numeric_accumulation_preserves_aliases_and_fallbacks() {
    let dir = temp_dir("numeric-accumulation");
    let out = dir.join("numeric.wasm");
    for release in [false, true] {
        code::compile_file(
            &fixture("stress_numeric_accumulation.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build numeric accumulation regression for wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_readonly_iteration_preserves_fallbacks_and_escaped_values() {
    let dir = temp_dir("readonly-iteration");
    let out = dir.join("readonly.wasm");
    for release in [false, true] {
        code::compile_file(
            &fixture("stress_readonly_iteration.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build readonly iteration regression for wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_format_callbacks_preserve_a_readonly_snapshot() {
    let dir = temp_dir("readonly-format-callback");
    let source = dir.join("callback.code");
    fs::write(
        &source,
        r#"
records = [{ x = 1 }]
Change {} =>
    records[0].x = 99
    return Changed {}
fraction = 1 / 3
i = 0
loop
    if i = 1, break
    row = records[i]
    rendered = "$fraction"
    assert row.x = 1
    assert records[0].x = 99
    i = i + 1
"#,
    )
    .unwrap();
    let out = dir.join("callback.wasm");
    for release in [false, true] {
        code::compile_file(&source, code::BuildTarget::Wasm, &out, release)
            .expect("build callback snapshot regression");
        let script = format!(
            r#"import {{ readFileSync }} from 'node:fs';
{WASM_HOST_JS}
let fired = false, exports;
for (const name of ['code_host_number_exact', 'code_host_number_shortest']) {{
    const original = env[name];
    env[name] = (...args) => {{
        if (!fired) {{
            fired = true;
            const bytes = enc.encode('{{"_class":"Change"}}');
            const at = exports.code_event_text_reserve(BigInt(bytes.length));
            new Uint8Array(memory.buffer).set(bytes, at);
            exports.code_event_fire(BigInt(bytes.length));
        }}
        return original(...args);
    }};
}}
const {{ instance }} = await WebAssembly.instantiate(readFileSync({out:?}), {{ env }});
exports = instance.exports;
memory = exports.memory;
exports.code_tell_failures();
if (exports.main() !== 0 || !fired) throw new Error('callback was not verified');
"#
        );
        let probe = dir.join("callback.mjs");
        fs::write(&probe, script).unwrap();
        let result = Command::new("node").arg(&probe).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shared_target_produces_a_loadable_library() {
    let dir = temp_dir("shared");
    let out = dir.join("libarith.so");
    code::compile_file(
        &fixture("arithmetic_basic.code"),
        code::BuildTarget::Shared,
        &out,
        false,
    )
    .expect("build --target shared");
    assert!(out.is_file(), "expected a .so at {}", out.display());

    // A `.so` whose only entry point is `main` is close to useless — the
    // real acceptance bar is that the dynamic loader accepts it: every
    // symbol resolved, any initializers run. `ctypes.CDLL` does exactly
    // that with nothing beyond the stdlib; where python3 is unavailable
    // the existence check above still stands.
    let probe = Command::new("python3")
        .arg("-c")
        .arg(format!("import ctypes; ctypes.CDLL({out:?})"))
        .output();
    match probe {
        Ok(output) if output.status.success() => {}
        Ok(output) => panic!(
            "built .so failed to load: {}",
            String::from_utf8_lossy(&output.stderr)
        ),
        Err(e) => eprintln!("note: python3 unavailable ({e}); skipped load check"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn static_target_produces_an_archive_holding_only_the_program_object() {
    let dir = temp_dir("static");
    let out = dir.join("libarith.a");
    code::compile_file(
        &fixture("arithmetic_basic.code"),
        code::BuildTarget::Static,
        &out,
        false,
    )
    .expect("build --target static");

    // `ar t` lists members. Exactly one is expected: the program object.
    // No runtime — `Static` deliberately never links one in (consumers of
    // the archive supply their own), so a second member would mean the
    // link step leaked into the archive step.
    let listing = Command::new("ar")
        .arg("t")
        .arg(&out)
        .output()
        .expect("run ar t");
    assert!(listing.status.success(), "ar t failed on {}", out.display());
    let members = String::from_utf8(listing.stdout).expect("ar t output is utf-8");
    // A BSD archive (macOS) lists its symbol index as a member of its own.
    assert_eq!(
        members
            .lines()
            .filter(|m| !m.starts_with("__.SYMDEF"))
            .collect::<Vec<_>>(),
        vec!["program.o"],
        "unexpected archive contents: {members}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_target_produces_a_runnable_module() {
    let dir = temp_dir("wasm");
    let out = dir.join("arith.wasm");
    code::compile_file(
        &fixture("arithmetic_basic.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build --target wasm");
    assert!(out.is_file(), "expected a wasm file at {}", out.display());

    assert!(fs::read_to_string(dir.join("host.mjs"))
        .unwrap()
        .contains("const DEBUG_MODULE_CALLS = true;"));
    run_wasm_under_node(&dir, &out);
    code::compile_file(
        &fixture("arithmetic_basic.code"),
        code::BuildTarget::Wasm,
        &out,
        true,
    )
    .expect("release wasm build");
    assert!(fs::read_to_string(dir.join("host.mjs"))
        .unwrap()
        .contains("const DEBUG_MODULE_CALLS = false;"));
    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// A handler may call itself, and in a browser too: the tree
/// walk, the mutual pair and the walk past the bound all answer, and 64
/// live frames of one handler fit in wasm's 1 MiB stack, dev and release.
#[test]
fn wasm_recursion_runs_within_its_bound() {
    let dir = temp_dir("wasm-recursion");
    let out = dir.join("recursion.wasm");
    for release in [false, true] {
        code::compile_file(
            &fixture("handler_recursion.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build the recursion fixture for wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A chain of handlers deep enough to use up a page's stack answers an
/// Exception that names it, instead of trapping in a `memset`.
/// Two thousand handlers, each holding 32 texts and calling the next —
/// distinct handlers, so the recursion bound is not what stops them. The
/// deepest frame that would have run short answers instead; the ones above
/// hand that answer up, and the program ends normally.
#[test]
fn wasm_deep_handler_chain_answers_instead_of_trapping() {
    let depth = 2000;
    let mut src = String::new();
    for k in 1..=depth {
        if k == depth {
            src.push_str(&format!(
                "H{k} {{ n ∈ Number }} =>\n    return Done {{ value = [\"$n\"] }}\n"
            ));
            continue;
        }
        src.push_str(&format!("H{k} {{ n ∈ Number }} =>\n"));
        for i in 1..=32 {
            src.push_str(&format!("    a{i} = \"{i}:$n\"\n"));
        }
        src.push_str(&format!(
            "    send H{} {{ n = n + 1 }} to this get r\n",
            k + 1
        ));
        src.push_str("    if r ∈ Exception, return r\n");
        let parts: Vec<String> = (1..=32).map(|i| format!("a{i}")).collect();
        src.push_str(&format!(
            "    return Done {{ value = [{}] }}\n",
            parts.join(", ")
        ));
    }
    src.push_str("send H1 { n = 1 } to this get answer\n");
    src.push_str("assert answer ∈ Exception\n");
    src.push_str("assert answer.source = \"runtime\"\n");
    let dir = temp_dir("wasm-deep-chain");
    let source = dir.join("chain.code");
    fs::write(&source, &src).unwrap();
    let out = dir.join("chain.wasm");
    for release in [false, true] {
        code::compile_file(&source, code::BuildTarget::Wasm, &out, release)
            .expect("build the deep chain for wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A browser rejects a single wasm function with more than 50,000 parameters
/// and locals. At `-O0`, LLVM's wasm backend used to assign a distinct local
/// to practically every intermediate produced by an application-sized style
/// object; the linker accepted it and the page then failed before `main`.
///
/// Keep this deliberately in one expression and build it without `--release`:
/// this is the development path that must still run in a browser.
#[test]
fn wasm_development_build_handles_an_application_sized_object() {
    let dir = temp_dir("wasm-large-object");
    let source = dir.join("large-object.code");
    let out = dir.join("large-object.wasm");
    let mut program = String::from("styles = {\n");
    for rule in 0..160 {
        program.push_str(&format!("    \".rule-{rule}\" = {{\n"));
        for property in 0..8 {
            program.push_str(&format!(
                "        property{property} = \"value-{rule}-{property}\"\n"
            ));
        }
        program.push_str("    }\n");
    }
    program.push_str(
        "}\n\
         assert styles[\".rule-0\"].property0 = \"value-0-0\"\n\
         assert styles[\".rule-159\"].property7 = \"value-159-7\"\n",
    );
    fs::write(&source, program).expect("write large object program");

    code::compile_file(&source, code::BuildTarget::Wasm, &out, false)
        .expect("development wasm build must stay below the browser local limit");
    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// Each frame retains a modest array across a nested dispatch. The old
/// implicit 64 KiB stack trapped in memset around the twelfth frame.
/// Exercise the same chain both during boot and after main has returned.
#[test]
fn wasm_nested_handlers_have_room_for_live_temporaries() {
    let dir = temp_dir("wasm-depth");
    let source = dir.join("depth.code");
    let mut program = String::new();
    for i in 0..32 {
        program.push_str(&format!("Hop{i} {{}} =>\n    values = ["));
        program.push_str(
            &(0..32)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        );
        program.push_str("]\n");
        if i < 31 {
            program.push_str(&format!("    send Hop{} {{}} to this get r\n", i + 1));
            program.push_str("    assert r.value = 42\n");
        }
        program.push_str("    assert values[31] = 31\n    return Answer { value = 42 }\n");
    }
    program.push_str("send Hop0 {} to this get r\nassert r.value = 42\n");
    fs::write(&source, program).expect("write nested handlers");
    for release in [false, true] {
        let out = dir.join("depth.wasm");
        code::compile_file(&source, code::BuildTarget::Wasm, &out, release)
            .expect("build nested handlers");
        let probe = dir.join("depth.mjs");
        fs::write(&probe, r#"
import { readFileSync } from 'node:fs';
import { createHost } from './host.mjs';
const host = createHost();
const { instance } = await WebAssembly.instantiate(readFileSync(new URL('./depth.wasm', import.meta.url)), { env: host.env });
if (host.start(instance) !== 0) throw new Error('boot failed');
for (let i = 0; i < 3; i++) {
    const answer = host.ask({ _class: 'Hop0' });
    if (answer?._class !== 'Answer' || answer.value !== 42)
        throw new Error('nested dispatch failed: ' + JSON.stringify(answer));
}
"#).expect("write nested dispatch probe");
        let result = Command::new("node").arg(&probe).output().expect("run node");
        assert!(
            result.status.success(),
            "nested wasm handlers (release={release}): {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Rendering a number as text has to spell it the same way whichever mode
/// produced the program — the interpreter, a native binary, or a wasm module.
/// The interpreter and the native binary are held to that by the fixture
/// harness; wasm is held to it here, by building the *same* fixture and
/// running it. Its asserts are the check: a disagreement ends the program,
/// which reaches the host as an error rather than a clean exit.
///
/// A feature has to behave identically everywhere.
/// The freestanding build has no float formatting of its own; the host
/// supplies the two missing pieces.
#[test]
fn wasm_spells_numbers_the_way_the_other_modes_do() {
    let dir = temp_dir("wasm-numbers");
    let out = dir.join("numbers.wasm");
    code::compile_file(
        &fixture("interp_number_text.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build interp_number_text.code --target wasm");

    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// Growing a list, text or object where it stands asks the
/// allocator how much room a block has, and wasm's allocator is the shim's
/// own, not glibc's — so the aliasing fixture runs there too.
#[test]
fn wasm_grows_values_in_place_with_the_same_answers() {
    utility_modules::fixture("strings", "in_place_growth.code");
}

/// Setting one part of a value (`fishes[1].x = 10`) copies a level only when
/// something else holds it — the same allocator question, so the same check
/// on wasm.
#[test]
fn wasm_sets_parts_with_the_same_answers() {
    let dir = temp_dir("wasm-set-parts");
    let out = dir.join("set_parts.wasm");
    code::compile_file(
        &fixture("set_parts.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build set_parts.code --target wasm");

    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// Bool payload writes must preserve aliases and the generic failure path in
/// both native and wasm loops; keep this regression out of the public gallery.
#[test]
fn boolean_part_writes_preserve_fallbacks_and_snapshots() {
    let dir = temp_dir("boolean-part-writes");
    let source = dir.join("boolean.code");
    fs::write(&source, include_str!("support/boolean_part_writes.code")).unwrap();
    let interpreted = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["run", "--interpret"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        interpreted.status.success(),
        "{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    for release in [false, true] {
        let binary = dir.join(format!("boolean-{release}"));
        code::compile_file(&source, code::BuildTarget::Exe, &binary, release).unwrap();
        let output = Command::new(&binary)
            .env("CODE_CHECK_LEAKS", "1")
            .env("MALLOC_PERTURB_", "173")
            .env("GLIBC_TUNABLES", "glibc.malloc.tcache_count=0")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "release={release}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let wasm = dir.join(format!("boolean-{release}.wasm"));
        code::compile_file(&source, code::BuildTarget::Wasm, &wasm, release).unwrap();
        run_wasm_under_node(&dir, &wasm);
    }
    let _ = fs::remove_dir_all(dir);
}

/// Reading a field or element without copying it points into
/// wasm's linear memory the same way; the cases where that could dangle,
/// run there too.
#[test]
fn wasm_reads_in_place_with_the_same_answers() {
    let dir = temp_dir("wasm-reads-in-place");
    let out = dir.join("reads_in_place.wasm");
    code::compile_file(
        &fixture("reads_in_place.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build reads_in_place.code --target wasm");

    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// A page goes on whatever a program says: there `Exit` is refused.
#[test]
fn a_page_is_not_ended() {
    let dir = temp_dir("wasm-exit");
    let source = dir.join("exit.code");
    let text = "send Exit { code = 3 } to core get refused\nassert refused ∈ Exception\n\
                assert refused.message = \"'Exit' ends a program that runs by itself, and this \
                one is held by another\"\n";
    fs::write(&source, text).unwrap();
    let out = dir.join("exit.wasm");
    code::compile_file(&source, code::BuildTarget::Wasm, &out, false).expect("build exit.code");
    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// Every key is stored with its hash, and every `.field` remembers where it
/// found the field last; wasm builds the same objects, so it runs the same
/// lookups.
#[test]
fn wasm_finds_fields_with_the_same_answers() {
    let dir = temp_dir("wasm-field-lookup");
    let out = dir.join("field_lookup.wasm");
    code::compile_file(
        &fixture("field_lookup.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build field_lookup.code --target wasm");

    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// Shapes live in the block header and the compiler's key lists; a read that
/// knows the shape reads the slot in line. The same cases on wasm, where a
/// pointer is 32 bits.
#[test]
fn wasm_reads_shaped_objects_with_the_same_answers() {
    let dir = temp_dir("wasm-shapes");
    let out = dir.join("shapes.wasm");
    code::compile_file(
        &fixture("shapes.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build shapes.code --target wasm");

    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// Large objects use the same index with wasm's 32-bit pointers.
#[test]
fn wasm_indexes_large_objects_with_the_same_answers() {
    let dir = temp_dir("wasm-object-index");
    for release in [false, true] {
        let out = dir.join("object_index.wasm");
        code::compile_file(
            &fixture("object_index.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build object_index.code --target wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_transfers_stack_values_with_the_same_answers() {
    let dir = temp_dir("wasm-stack-transfer");
    for release in [false, true] {
        let out = dir.join("stack_transfer.wasm");
        code::compile_file(
            &fixture("stack_transfer.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build stack_transfer.code --target wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wasm_appends_interpolations_with_the_same_answers() {
    let dir = temp_dir("wasm-text-append");
    for release in [false, true] {
        let out = dir.join("text_append.wasm");
        code::compile_file(
            &fixture("text_append.code"),
            code::BuildTarget::Wasm,
            &out,
            release,
        )
        .expect("build text_append.code --target wasm");
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `∈` a declared type walks the compiler's description of it in the
/// runtime (`code_is_type`); on wasm a node's pointers are 32 bits, so its
/// number sits at another offset.
#[test]
fn wasm_asks_types_with_the_same_answers() {
    let dir = temp_dir("wasm-types");
    let out = dir.join("types.wasm");
    // What a value's type is, and what a handler asks of what comes in.
    for name in [
        "types.code",
        "rule_handler_looks_when_it_comes_in.code",
        "rule_handler_field_list.code",
    ] {
        code::compile_file(&fixture(name), code::BuildTarget::Wasm, &out, false)
            .unwrap_or_else(|e| panic!("build {name} --target wasm: {e}"));
        run_wasm_under_node(&dir, &out);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The search for a fraction's shortest spelling starts at the length the
/// page says can first succeed (`code_host_number_shortest`) rather than at
/// one. That may only skip candidates, never change the answer: so a few
/// thousand doubles drawn from every magnitude, with their bits chosen at
/// random, must spell exactly as Rust spells them.
#[test]
// 2181495296738027.25 is written as the tie runtime.c's comment cites, not as
// the double it rounds to
#[allow(clippy::excessive_precision)]
fn wasm_spells_random_fractions_as_rust_does() {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut program = String::new();
    let mut written = 0;
    while written < 2000 {
        // random mantissa and sign; a binary exponent from 2^-40 to 2^50,
        // so the literal written positionally stays a sensible length
        let bits = next();
        let exponent = (bits >> 52) % 91;
        let x = f64::from_bits((bits & 0x800f_ffff_ffff_ffff) | ((1023 - 40 + exponent) << 52));
        // fractions only: whole numbers take the `%lld` path
        if x.fract() == 0.0 {
            continue;
        }
        let spelled = format!("{x}");
        program.push_str(&format!(
            "x{written} = {spelled}\nassert \"$x{written}\" = \"{spelled}\"\n"
        ));
        written += 1;
    }
    // and the everyday kind: coordinates, alphas and ties at a few digits
    for (i, x) in [
        0.1_f64,
        0.7,
        123.45,
        -3.3,
        0.125,
        2.675,
        1.0005,
        2181495296738027.25,
        9.95,
        0.3 * 3.0,
    ]
    .iter()
    .enumerate()
    {
        program.push_str(&format!("y{i} = {x}\nassert \"$y{i}\" = \"{x}\"\n"));
    }
    let dir = temp_dir("wasm-random-numbers");
    let source = dir.join("random_numbers.code");
    fs::write(&source, program).expect("write the program");
    let out = dir.join("random_numbers.wasm");
    code::compile_file(&source, code::BuildTarget::Wasm, &out, false).expect("build --target wasm");
    run_wasm_under_node(&dir, &out);
    let _ = fs::remove_dir_all(&dir);
}

/// A wasm build writes the page's half beside the module, holding the halves
/// of the modules it linked and no others.
///
/// The two are one artifact in two pieces: every browser module leaves a
/// function undefined for the page to fill in, and so does the language,
/// which has no operating system to ask for a clock. Emitting it here rather
/// than making it something to install is what keeps them the same age —
/// nothing fetches it and nothing pins it, so it cannot be a version behind
/// the runtime it answers.
///
/// An extra import would be harmless — a module fails to instantiate for one
/// it *needs* and does not have, never for one it was handed anyway — so what
/// this holds is not correctness but honesty: an application does not carry
/// the browser half of a module it never mentioned.
#[test]
fn a_wasm_build_writes_the_pages_half_beside_it() {
    let dir = temp_dir("wasm-host");
    let out = dir.join("nested/app.wasm");
    fs::create_dir_all(out.parent().unwrap()).expect("create output directory");
    code::compile_file(
        &fixture("arithmetic_basic.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build --target wasm");

    // Beside the module, not beside the source: a page loads them from the
    // same directory, and the `import` is a sibling path.
    let host = out.parent().unwrap().join("host.mjs");
    let text = fs::read_to_string(&host).expect("host.mjs written beside the module");

    // The language's own half is always there — a freestanding build cannot
    // tell the time or spell a fraction and asks for both — and so is the one
    // door a browser module reaches its half through.
    for needed in [
        "code_host_now",
        "code_host_tz_offset",
        "code_host_error",
        "code_host_number_exact",
        "code_host_number_parse",
        "code_host_number_shortest",
        "code_event_fire",
        "code_web_ask",
    ] {
        assert!(
            text.contains(needed),
            "the page's half is missing '{needed}' — a module that needs it would \
             fail to instantiate with nothing said about why"
        );
    }
    // This program linked no modules, so no module's half came with it.
    assert!(
        !text.contains("localStorage") && !text.contains("replaceChildren"),
        "a program that linked no browser module still carries one's half"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A page fires back a whole particle, and the program's own handler answers
/// it.
///
/// What is held here: fields of the application's own choosing arrive as
/// themselves — a number is a number, `true` is a Bool, a list is a list, a
/// nested object is an object — text keeps its escapes and its non-ASCII, a
/// particle nobody handles is silence rather than an error, and text that is
/// not a particle at all is refused rather than half-read.
///
/// And the one that took longest to see: all of this happens *after* `main`
/// has returned. On a page that is not the program ending, so a wasm build
/// skips the end-of-run sweep; with the sweep in place the first click found
/// a program whose state had already been freed.
///
/// The handlers report by making a long fractional number (a third) into
/// text, which a freestanding build cannot do for itself and asks the host
/// to; a short one like 0.5 it writes itself. Counting
/// those calls is what tells a right particle from a wrong one: an assert
/// would not do, because a failing assert inside a handler is an `Exception`
/// handed back to whoever emitted, not the end of the program.
#[test]
fn a_page_fires_events_back_into_the_program() {
    let dir = temp_dir("wasm-events");
    let out = dir.join("events.wasm");
    code::compile_file(
        &fixture("wasm_events.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build wasm_events.code --target wasm");

    let probe = dir.join("fire.mjs");
    fs::write(
        &probe,
        format!(
            "import {{ readFileSync }} from 'node:fs';\n\
             {WASM_HOST_JS}\
             let answered = 0;\n\
             const spelled = env.code_host_number_exact;\n\
             env.code_host_number_exact = (v, p, c) => {{ answered++; return spelled(v, p, c); }};\n\
             const {{ instance }} = await WebAssembly.instantiate(readFileSync({out:?}), {{ env }});\n\
             memory = instance.exports.memory;\n\
             instance.exports.code_tell_failures();\n\
             if (instance.exports.main() !== 0) throw new Error('main returned an error');\n\
             const e = instance.exports;\n\
             const send = (text) => {{\n\
               const b = enc.encode(text);\n\
               const at = e.code_event_text_reserve(BigInt(b.length));\n\
               if (b.length > Number(e.code_event_text_capacity())) throw new Error('event does not fit');\n\
               new Uint8Array(memory.buffer).set(b, at);\n\
               const before = answered;\n\
               e.code_event_fire(BigInt(b.length));\n\
               return answered - before;\n\
             }};\n\
             const fire = (particle) => send(JSON.stringify(particle));\n\
             const check = (what, got, want) => {{\n\
               if (got !== want) throw new Error(what + ': answered ' + got + ', wanted ' + want);\n\
             }};\n\
             check('a particle with fields of its own did not arrive whole',\n\
               fire({{ _class: 'Removed', id: 7, confirmed: true }}), 1);\n\
             check('a different field value was treated as the right one',\n\
               fire({{ _class: 'Removed', id: 8, confirmed: true }}), 0);\n\
             check('every kind did not arrive as itself',\n\
               fire({{ _class: 'Kinds', count: 3, ratio: 1.5, on: true, off: false,\n\
                       nothing: null, list: ['a', 'b'], nested: {{ deep: 'yes' }} }}), 1);\n\
             check('text lost an escape or a character above ASCII',\n\
               fire({{ _class: 'Typed', value: 'a\"b\\\\c\\nd \\u2014 \\u00e7' }}), 1);\n\
             check('a class nobody handles was not silent', fire({{ _class: 'Nobody' }}), 0);\n\
             check('text that is not JSON was not refused', send('not json at all'), 0);\n\
             check('a value that is not an object was not refused', send('[1, 2]'), 0);\n\
             check('an object with no _class was not refused', send('{{\"id\": 7}}'), 0);\n\
             // A recording. The buffer used to be a fixed 64 KB, and a page that\n\
             // wrote more was cut off mid-JSON and refused — the program simply\n\
             // never heard it. It grows now, and moves when it does.\n\
             const big = 'a'.repeat(300 * 1024);\n\
             check('a 300 KB event did not arrive whole',\n\
               fire({{ _class: 'Recorded', audio: big, size: big.length }}), 1);\n\
             check('a small event after a large one did not arrive',\n\
               fire({{ _class: 'Removed', id: 7, confirmed: true }}), 1);\n\
             check('a larger event still did not arrive whole',\n\
               fire({{ _class: 'Recorded', audio: big + big + big, size: big.length * 3 }}), 1);\n\
             // And again, many times over. The heap was a bump pointer over a\n\
             // fixed 16 MB whose free did nothing, so a page died after a\n\
             // while — or at once, handed a few of these. It frees now.\n\
             for (let i = 0; i < 60; i++) {{\n\
               check('event ' + i + ' of a long run did not arrive',\n\
                 fire({{ _class: 'Recorded', audio: big + big + big, size: big.length * 3 }}), 1);\n\
             }}\n"
        ),
    )
    .expect("write event probe");

    let output = Command::new("node")
        .arg(&probe)
        .output()
        .expect("run wasm under node");
    assert!(
        output.status.success(),
        "firing events into the module failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A host asks the program a question and gets the answer back.
///
/// `code_event_fire` tells: the handler runs and whatever it returned is let
/// go of, because a click has happened whether or not the program has an
/// opinion. `code_event_ask` is the other kind — the caller is waiting inside
/// its own call and what it does next depends on what comes back.
///
/// That is what lets a page put a program in the middle of something: a shell
/// hosting another application can be asked, in the language, whether the
/// guest may do what it just asked to do.
#[test]
fn a_host_can_ask_the_program_and_be_answered() {
    let dir = temp_dir("wasm-ask");
    let out = dir.join("ask.wasm");
    code::compile_file(
        &fixture("wasm_ask.code"),
        code::BuildTarget::Wasm,
        &out,
        false,
    )
    .expect("build wasm_ask.code --target wasm");

    let probe = dir.join("ask.mjs");
    fs::write(
        &probe,
        format!(
            "import {{ readFileSync }} from 'node:fs';\n\
             {WASM_HOST_JS}\
             const {{ instance }} = await WebAssembly.instantiate(readFileSync({out:?}), {{ env }});\n\
             memory = instance.exports.memory;\n\
             instance.exports.code_tell_failures();\n\
             if (instance.exports.main() !== 0) throw new Error('main returned an error');\n\
             const e = instance.exports;\n\
             const ask = (particle) => {{\n\
               const b = enc.encode(JSON.stringify(particle));\n\
               const at = e.code_event_text_reserve(BigInt(b.length));\n\
               if (b.length > Number(e.code_event_text_capacity())) throw new Error('question does not fit');\n\
               new Uint8Array(memory.buffer).set(b, at);\n\
               const back = Number(e.code_event_ask(BigInt(b.length)));\n\
               return back === 0 ? null : JSON.parse(dec.decode(new Uint8Array(memory.buffer, at, back)));\n\
             }};\n\
             const check = (what, got, want) => {{\n\
               if (JSON.stringify(got) !== JSON.stringify(want)) {{\n\
                 throw new Error(what + ': got ' + JSON.stringify(got));\n\
               }}\n\
             }};\n\
             check('an allowed guest was not told so',\n\
               ask({{ _class: 'MayDraw', app: 'trusted', into: '#app' }}),\n\
               {{ _class: 'Allowed', into: '#guest-trusted' }});\n\
             check('a refusal did not come back',\n\
               ask({{ _class: 'MayDraw', app: 'other', into: '#app' }}),\n\
               {{ _class: 'Refused', reason: 'other may not draw at #app' }});\n\
             check('a number did not survive the answer',\n\
               ask({{ _class: 'Count', of: ['a', 'b', 'c'] }}),\n\
               {{ _class: 'Counted', value: 3 }});\n\
             // Nobody handles it, so nothing answers — and a host has to be\n\
             // able to tell that from an answer.\n\
             check('a class nobody handles was not silence', ask({{ _class: 'Nobody' }}), null);\n\
             // The same question twice must answer the same way: the answer is\n\
             // written over the buffer the question came in on.\n\
             check('asking twice did not answer twice',\n\
               ask({{ _class: 'MayDraw', app: 'trusted', into: '#app' }}),\n\
               {{ _class: 'Allowed', into: '#guest-trusted' }});\n"
        ),
    )
    .expect("write ask probe");

    let output = Command::new("node")
        .arg(&probe)
        .output()
        .expect("run wasm under node");
    assert!(
        output.status.success(),
        "asking the program failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Instantiate `module` under Node with the host above and run its `main`,
/// failing the test with whatever Node reported if it does not come back 0.
fn run_wasm_under_node(dir: &Path, module: &Path) {
    let probe = dir.join("run-wasm.mjs");
    fs::write(
        &probe,
        format!(
            "import {{ readFileSync }} from 'node:fs';\n\
             {WASM_HOST_JS}\
             const {{ instance }} = await WebAssembly.instantiate(readFileSync({module:?}), {{ env }});\n\
             memory = instance.exports.memory;\n\
             if (typeof instance.exports.main !== 'function') throw new Error('main was not exported');\n\
             instance.exports.code_tell_failures();\n\
             if (instance.exports.main() !== 0) throw new Error('main returned an error');\n"
        ),
    )
    .expect("write wasm probe");
    let output = Command::new("node")
        .arg(&probe)
        .output()
        .expect("run wasm under node");
    assert!(
        output.status.success(),
        "node could not run wasm: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cli_default_output_name_follows_the_target() {
    let dir = temp_dir("cli");
    // Copy the fixture in rather than pointing at tests/: the default output
    // path derives from the input, and building would leave a `build/`
    // directory among the fixtures.
    let src = dir.join("arith.code");
    fs::copy(fixture("arithmetic_basic.code"), &src).expect("copy fixture");

    // File first, flags after — the same shape as `-o` (see `main.rs`).
    let status = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("build")
        .arg(&src)
        .args(["--target", "shared"])
        .current_dir(&dir)
        .status()
        .expect("spawn code build");
    assert!(status.success(), "code build --target shared failed");
    assert!(
        dir.join("build/libarith.so").is_file(),
        "expected build/libarith.so beside the source in {}",
        dir.display()
    );

    // And the `build/` is beside the *source*, not in the working directory —
    // the two are the same above, which is why this second case exists: it is
    // the only shape that tells them apart.
    let nested = dir.join("src");
    fs::create_dir_all(&nested).expect("create src/");
    let nested_src = nested.join("deep.code");
    fs::copy(fixture("arithmetic_basic.code"), &nested_src).expect("copy fixture");
    let status = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("build")
        .arg("src/deep.code")
        .current_dir(&dir)
        .status()
        .expect("spawn code build");
    assert!(status.success(), "code build src/deep.code failed");
    assert!(
        nested
            .join(format!("build/deep{}", std::env::consts::EXE_SUFFIX))
            .is_file(),
        "expected src/build/deep beside its source in {}",
        dir.display()
    );
    assert!(
        !dir.join("build/deep").exists(),
        "the artifact landed in the working directory's build/ rather than beside the source"
    );

    // Every flag has a short form: `-t`, `-r`, `-o`. Checked together, since
    // one argument loop parses them and a rewrite would drop them together.
    let status = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("build")
        .arg("src/deep.code")
        .args(["-t", "static", "-r", "-o", "short.a"])
        .current_dir(&dir)
        .status()
        .expect("spawn code build");
    assert!(status.success(), "short flags were not accepted");
    assert!(dir.join("short.a").is_file());

    // An unparseable target value is a usage error, reported as such.
    let output = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("build")
        .arg(&src)
        .args(["--target", "bogus"])
        .current_dir(&dir)
        .output()
        .expect("spawn code build");
    assert!(!output.status.success(), "bogus target must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unknown target 'bogus'"),
        "usage error should name the bad value, got: {stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `--release` is the only knob in `code build` that changes nothing about
/// what a program *means*, which makes it the easy one to break silently:
/// drop the plumbing anywhere between the CLI flag and
/// `create_target_machine` and every test still passes. So this asserts the
/// two settings actually produce different output — and that the optimized
/// one still runs, since `-O2` is the path no other test in the suite
/// exercises now that the default is `-O0`.
#[test]
fn release_optimizes_and_the_default_does_not() {
    let dir = temp_dir("release");
    let source = fixture("object_merge.code");

    // Compared at the *object* level, and by content rather than length.
    // Both of those are load-bearing. An earlier version of this test
    // compared the sizes of two linked executables and passed locally while
    // failing on CI, where the linker's section padding happened to round
    // both to the same length — the objects underneath differed all along.
    // No linker sits between `compile_to_object` and the flag, so nothing
    // can absorb the difference here.
    let program = {
        let text = fs::read_to_string(&source).expect("read fixture");
        let lexed = code::lexer::tokenize(&text).expect("tokenize fixture");
        code::parser::parse(&lexed).expect("parse fixture")
    };
    let mut objects = Vec::new();
    for (name, release) in [("dev.o", false), ("release.o", true)] {
        let path = dir.join(name);
        code::codegen::compile_to_object(&program, code::BuildTarget::Exe, &path, release)
            .expect("compile to object");
        objects.push(fs::read(&path).expect("read object"));
    }
    assert_ne!(
        objects[0],
        objects[1],
        "-O0 and -O2 produced byte-identical objects ({} bytes) — \
         the flag is not reaching the target machine",
        objects[0].len()
    );

    // Then end to end, where the optimizer has to not have changed what the
    // program means. The fixture is a wall of asserts, so a non-zero exit is
    // the program itself reporting that it did.
    let release = dir.join("release");
    code::compile_file(&source, code::BuildTarget::Exe, &release, true).expect("build --release");
    let status = Command::new(&release).status().expect("run release build");
    assert!(status.success(), "release build failed its own assertions");

    // And the CLI half: the flag is spelled the way the usage string
    // promises, and does not fall through to `unknown argument`.
    let output = Command::new(env!("CARGO_BIN_EXE_code"))
        .arg("build")
        .arg(&source)
        .arg("--release")
        .args(["-o", &dir.join("cli").display().to_string()])
        .output()
        .expect("spawn code build --release");
    assert!(
        output.status.success(),
        "code build --release failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// An application and its modules in **one** `.wasm`, with nothing left to
/// load.
///
/// This is what a `.a` is for on this target. A `.so` is opened while the
/// program runs and wasm has no way to do that; a `.a` is linked in before
/// there is a `.wasm` at all, so the module's code ends up inside the same
/// module as the application and the runtime. The alternative — several wasm
/// modules instantiated separately and wired together from JavaScript — is
/// the host's business and not a `link`.
///
/// The module here is C rather than Rust on purpose. A Rust `staticlib` for
/// wasm32 brings its own standard library and allocator into a link that is
/// deliberately freestanding, which is a real question and not this one.
/// This test asks only whether the static-module contract survives the change
/// of target.
///
/// Skipped where the wasm toolchain is not installed. `clang` targeting
/// wasm32 is needed to compile the module, and a symbol reader that
/// understands wasm objects (`llvm-nm`) to discover its prefix — the system
/// `nm` reads a native `.a` and not this one.
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "the wasm archive's symbols are read with GNU or LLVM tools this runner lacks"
)]
fn a_wasm_build_links_a_static_module_into_the_same_module() {
    if !tool_exists("clang") {
        eprintln!("skipped: needs clang to build a wasm .a");
        return;
    }

    let dir = temp_dir("wasm-static");
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/native_modules/test_wasm_static/test_wasm_static.c");
    let obj = dir.join("module.o");
    let archive = dir.join("test_wasm_static.a");

    let compiled = Command::new("clang")
        .args([
            "--target=wasm32-unknown-unknown",
            "-nostdlib",
            "-fno-builtin",
        ])
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .arg("-c")
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .output()
        .expect("run clang for the wasm module");
    assert!(
        compiled.status.success(),
        "clang could not build the wasm module: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    // GNU `ar` writes the archive fine — it is only *reading* a wasm member
    // that it cannot do, which is the loader's problem and not this step's.
    let archived = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .arg(&obj)
        .status()
        .expect("run ar");
    assert!(archived.success(), "ar failed");

    // The program links it by path and emits to it like any other module.
    let program = dir.join("app.code");
    fs::write(
        &program,
        format!(
            "link {:?} as m\n\nsend Double {{ value = 21 }} to m get r\nassert r.value = 42\n",
            archive.to_string_lossy()
        ),
    )
    .expect("write program");

    let out = dir.join("app.wasm");
    code::compile_file(&program, code::BuildTarget::Wasm, &out, false)
        .expect("build a wasm program that links a .a module");
    assert!(out.is_file(), "expected {}", out.display());

    // One file, and the module's answer inside it: the `assert` above is the
    // check, and it ends the program — which reaches the host as an error
    // rather than a clean exit — if the module did not multiply.
    run_wasm_under_node(&dir, &out);

    let _ = fs::remove_dir_all(&dir);
}

/// Two archives naming their exports the same way are refused by name.
///
/// The linker used to be the one to notice, with `duplicate symbol`. A wasm
/// link no longer lets it: Rust puts a panic handler in every archive it
/// produces, so two Rust modules always collide there and duplicates had to
/// be allowed for a web application to link at all. That is fine for a panic
/// handler and not fine for a module's exports — one would quietly replace
/// the other — so the case that actually matters is checked by name instead,
/// before anything is linked.
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "the wasm archive's symbols are read with GNU or LLVM tools this runner lacks"
)]
fn two_static_modules_sharing_a_prefix_are_refused() {
    if !tool_exists("clang") {
        eprintln!("skipped: needs clang to build a wasm .a");
        return;
    }

    let dir = temp_dir("wasm-static-clash");
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/native_modules/test_wasm_static/test_wasm_static.c");
    let obj = dir.join("module.o");
    let compiled = Command::new("clang")
        .args([
            "--target=wasm32-unknown-unknown",
            "-nostdlib",
            "-fno-builtin",
        ])
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .arg("-c")
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .output()
        .expect("run clang for the wasm module");
    assert!(
        compiled.status.success(),
        "clang could not build the wasm module: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    // The same object in two archives: different files, one prefix — which
    // is exactly the shape a second module built from a copied template
    // arrives in.
    let mut archives = Vec::new();
    for name in ["first.a", "second.a"] {
        let archive = dir.join(name);
        let archived = Command::new("ar")
            .arg("rcs")
            .arg(&archive)
            .arg(&obj)
            .status()
            .expect("run ar");
        assert!(archived.success(), "ar failed");
        archives.push(archive);
    }

    let program = dir.join("app.code");
    fs::write(
        &program,
        format!(
            "link {:?} as a\nlink {:?} as b\n\nsend Double {{ value = 21 }} to a get r\n",
            archives[0].to_string_lossy(),
            archives[1].to_string_lossy()
        ),
    )
    .expect("write program");

    let out = dir.join("app.wasm");
    let error = code::compile_file(&program, code::BuildTarget::Wasm, &out, false)
        .expect_err("two archives sharing a prefix must be refused");
    assert!(
        error.contains("wasmmath_code_module_*")
            && error.contains("first.a")
            && error.contains("second.a"),
        "the refusal should name the prefix and both archives, got: {error}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A `json` from before 2.38 asked the page, which has no `json` any more.
/// Module pins move apart from the compiler, so the two do meet: the build
/// must say so, not write an app that stops at its first call in a browser.
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "the wasm archive's symbols are read with GNU or LLVM tools this runner lacks"
)]
fn a_module_from_before_its_page_half_went_is_refused() {
    if !tool_exists("clang") {
        eprintln!("skipped: needs clang to build a wasm .a");
        return;
    }

    let dir = temp_dir("wasm-old-module");
    let build = |name: &str, asks: bool| {
        let src = dir.join(format!("{name}.c"));
        let call = if asks {
            "code_web_ask(\"json\", 4, 0, 0, 0, 0);"
        } else {
            ""
        };
        fs::write(
            &src,
            format!(
                "#include \"code_abi.h\"\n\
                 long long code_web_ask(const char *, long long, const char *, long long, \
                 char *, long long);\n\
                 unsigned int json_code_module_abi_version(void) {{ return CODE_ABI_VERSION; }}\n\
                 void json_code_module_dispatch(CodeValue *out, const CodeValue *particle) {{ \
                 (void)particle; {call} code_null(out); }}\n"
            ),
        )
        .expect("write the module");
        let obj = dir.join(format!("{name}.o"));
        let compiled = Command::new("clang")
            .args(["--target=wasm32-unknown-unknown", "-nostdlib", "-I"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
            .arg("-c")
            .arg(&src)
            .arg("-o")
            .arg(&obj)
            .output()
            .expect("run clang for the wasm module");
        assert!(
            compiled.status.success(),
            "clang could not build the wasm module: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let archive = dir.join(format!("{name}.a"));
        let archived = Command::new("ar")
            .arg("rcs")
            .arg(&archive)
            .arg(&obj)
            .status()
            .expect("run ar");
        assert!(archived.success(), "ar failed");

        let program = dir.join(format!("{name}.code"));
        fs::write(
            &program,
            format!(
                "link {:?} as j\n\nsend Parse {{ text = \"1\" }} to j get r\n",
                archive.to_string_lossy()
            ),
        )
        .expect("write program");
        let out = dir.join(format!("{name}.wasm"));
        let built = code::compile_file(&program, code::BuildTarget::Wasm, &out, false);
        (built, out)
    };

    let (built, out) = build("old_json", true);
    let error = built.expect_err("a json that asks the page must be refused");
    assert!(
        error.contains("old_json.a") && error.contains("install 'json' 2.38.0 or newer"),
        "the refusal should name the archive and the way out, got: {error}"
    );
    assert!(!out.exists(), "a refused build left {}", out.display());

    let (built, _) = build("new_json", false);
    built.expect("a json that answers for itself links");

    let _ = fs::remove_dir_all(&dir);
}

/// A `.so` still cannot be linked into wasm, and the refusal says why rather
/// than repeating the old blanket "supply modules from the host".
#[test]
fn a_wasm_build_still_refuses_a_shared_module() {
    let dir = temp_dir("wasm-so");
    let program = dir.join("app.code");
    fs::write(&program, "link \"whatever.so\" as m\n").expect("write program");
    let err = code::compile_file(
        &program,
        code::BuildTarget::Wasm,
        &dir.join("app.wasm"),
        false,
    )
    .expect_err("a .so link must be refused for wasm");
    assert!(err.contains("wasm"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}

fn tool_exists(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// The page's half is composed from the modules a program linked.
///
/// A module for the browser is two pieces of code and keeps them together —
/// its `page.mjs` sits beside its Rust — so this is the step that puts the
/// second halves of exactly the linked ones into one file. Held here rather
/// than only through a build, so the shape of the composition is checked
/// without compiling anything.
#[test]
fn the_pages_half_holds_the_linked_modules_and_no_others() {
    // A half is recognised by something only it does, rather than by a name
    // it exports: every module reaches its half through the one door, so
    // there are no per-module imports left to look for.
    let none = code::web_host_source(&[]);
    assert!(
        none.contains("code_host_now") && none.contains("code_web_ask"),
        "the language's own half is not there"
    );
    for absent in [
        "ctx.log",
        "replaceChildren",
        "localStorage",
        "hashchange",
        "setTimeout",
    ] {
        assert!(
            !none.contains(absent),
            "a program that linked nothing still carries a module's half ('{absent}')"
        );
    }

    let console = code::web_host_source(&["console"]);
    assert!(console.contains("ctx.log"), "console's half is missing");
    assert!(
        !console.contains("replaceChildren"),
        "an application that linked only `console` carries `dom`'s half too"
    );

    let two = code::web_host_source(&["dom", "storage"]);
    for needed in ["replaceChildren", "localStorage"] {
        assert!(two.contains(needed), "'{needed}' is missing");
    }
    assert!(
        !two.contains("hashchange"),
        "a module nobody linked came along anyway"
    );

    // Most `.a`s a wasm program links have nothing to say to a page, and
    // that is not an error — it is what a module without a browser half is.
    let plain = code::web_host_source(&["wasmmath"]);
    assert_eq!(
        plain, none,
        "a module with no browser half changed the file"
    );

    // Nothing is left of the marker the halves are pasted into: a stray
    // comment would be harmless, a stray one *inside an array literal* is
    // how a trailing comma becomes a syntax error in the page.
    assert!(!two.contains("__CODE_WEB_PARTS__"));
}

/// `--timings` names every stage a native build goes through and
/// a total, and the functions with the most IR — on stderr, so a build's own
/// output is untouched. `CODE_TIMINGS=1` does the same for a build another
/// tool starts. Without either, a build says nothing extra.
#[test]
fn timings_name_each_stage_only_when_asked() {
    let dir = temp_dir("timings");
    let src = dir.join("arith.code");
    fs::copy(fixture("arithmetic_basic.code"), &src).expect("copy fixture");
    let build = |extra: &[&str], env: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_code"));
        cmd.arg("build")
            .arg(&src)
            .args(["-o", "arith"])
            .args(extra)
            .current_dir(&dir);
        cmd.env_remove("CODE_TIMINGS");
        if let Some(value) = env {
            cmd.env("CODE_TIMINGS", value);
        }
        let output = cmd.output().expect("spawn code build");
        assert!(
            output.status.success(),
            "code build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (stdout, stderr) = build(&["--timings"], None);
    assert!(
        stdout.is_empty(),
        "timings must not touch stdout, got: {stdout}"
    );
    for stage in [
        "load and parse",
        "checks",
        "IR generation",
        "IR verify",
        "LLVM backend",
        "link",
        "other",
        "total",
        "IR: ",
        "main",
    ] {
        assert!(
            stderr.contains(stage),
            "no '{stage}' in the report:\n{stderr}"
        );
    }
    let (_, by_env) = build(&[], Some("1"));
    assert!(
        by_env.contains("LLVM backend"),
        "CODE_TIMINGS=1 gave no report:\n{by_env}"
    );
    let (_, quiet) = build(&[], None);
    assert!(quiet.is_empty(), "a plain build printed: {quiet}");
    let (_, off) = build(&[], Some("0"));
    assert!(off.is_empty(), "CODE_TIMINGS=0 printed: {off}");
    let _ = fs::remove_dir_all(&dir);
}

/// The runtime comes compiled with `code`. When it is not —
/// `CODE_RUNTIME_FROM_SOURCE=1` stands in for a `code` built without a C
/// compiler — the first build compiles it and keeps it in the shared cache,
/// and the next build uses the kept object instead of compiling again.
#[test]
fn a_runtime_compiled_from_source_is_cached_and_reused() {
    let dir = temp_dir("runtime-cache");
    let cache = dir.join("cache");
    let src = dir.join("arith.code");
    fs::copy(fixture("arithmetic_basic.code"), &src).expect("copy fixture");
    let build = |out: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_code"))
            .arg("build")
            .arg(&src)
            .args(["--timings", "-o", out])
            .env("CODE_RUNTIME_FROM_SOURCE", "1")
            .env("CODE_CACHE_DIR", &cache)
            .current_dir(&dir)
            .output()
            .expect("spawn code build");
        assert!(
            output.status.success(),
            "code build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            Command::new(dir.join(out))
                .status()
                .expect("run it")
                .success(),
            "{out} did not run"
        );
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let first = build("first");
    assert!(
        first.contains("runtime compile"),
        "the first build did not compile the runtime:\n{first}"
    );
    let kept: Vec<_> = fs::read_dir(cache.join("runtime"))
        .expect("a runtime cache")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        kept.len() == 1 && kept[0].ends_with("-exe.o"),
        "expected one cached exe runtime, found {kept:?}"
    );
    let second = build("second");
    assert!(
        !second.contains("runtime compile"),
        "the second build compiled again:\n{second}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A program large enough to be compiled in parts on several cores:
/// handlers that read and write the program's top-level state
/// and call one another across parts, so a part that lost a function or a
/// global would fail to link or answer wrongly.
fn large_program(handlers: usize) -> String {
    let mut src = String::from("total = 0\nlabel = \"\"\n");
    for i in 0..handlers {
        // Each calls the next — never the last back to the first: a
        // handler cannot re-enter one that is running.
        let onward = if i + 1 < handlers {
            format!(
                "\x20   if depth > 0\n\
                 \x20       send H{} {{ x = x, depth = depth - 1 }} to this get deeper\n\
                 \x20       return R {{ value = a + deeper.value, text = label, size = item.a }}\n",
                i + 1
            )
        } else {
            String::new()
        };
        src.push_str(&format!(
            "H{i} {{ x ∈ Number, depth ∈ Number }} =>\n\
             \x20   a = x * {i} + 1\n\
             \x20   b = a - x / 2 + {i} * 3\n\
             \x20   c = (a + b) * (a - b) + {i}\n\
             \x20   total = total + x\n\
             \x20   label = \"h{i}-$a\"\n\
             \x20   items = [a, b, c, a + b, a * 2, b * 2]\n\
             \x20   item = {{ name = \"h{i}\", a = a, b = b, c = c }}\n\
             {onward}\
             \x20   return R {{ value = a, text = label, size = items[0] }}\n"
        ));
    }
    let mut calls = 0;
    for i in 0..handlers {
        let value = if i + 1 < handlers {
            (2 * i + 1) + (2 * (i + 1) + 1)
        } else {
            2 * i + 1
        };
        calls += if i + 1 < handlers { 2 } else { 1 };
        // `label` is the program's own state: the handler called last wrote it.
        let last = if i + 1 < handlers { i + 1 } else { i };
        src.push_str(&format!(
            "send H{i} {{ x = 2, depth = 1 }} to this get r{i}\n\
             assert r{i}.value = {value}\n\
             assert r{i}.text = \"h{last}-{}\"\n",
            2 * last + 1,
        ));
    }
    src.push_str(&format!("assert total = {}\n", 2 * calls));
    src
}

/// The same program comes out byte for byte the same whatever the number of
/// cores compiles it, and it runs.
#[test]
fn a_large_program_builds_the_same_on_any_number_of_cores() {
    let dir = temp_dir("parts");
    let src = dir.join("large.code");
    fs::write(&src, large_program(120)).expect("write the program");
    let build = |jobs: &str, sub: &str, target: &str| {
        let out = dir.join(sub);
        fs::create_dir_all(&out).expect("create output dir");
        let artifact = out.join(if target == "shared" {
            "large.so"
        } else {
            "large"
        });
        let output = Command::new(env!("CARGO_BIN_EXE_code"))
            .arg("build")
            .arg(&src)
            .args(["--target", target, "--release", "--timings", "-o"])
            .arg(&artifact)
            .env("CODE_BUILD_JOBS", jobs)
            // The code generator itself, every time — not the build cache.
            .env("CODE_CACHE", "0")
            .output()
            .expect("spawn code build");
        assert!(
            output.status.success(),
            "build with {jobs} job(s) failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = String::from_utf8_lossy(&output.stderr).into_owned();
        (
            fs::read(&artifact).expect("read the artifact"),
            artifact,
            report,
        )
    };
    let (one, exe, report) = build("1", "one", "exe");
    let instructions: usize = report
        .lines()
        .find_map(|l| l.strip_prefix("IR: "))
        .and_then(|l| l.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .expect("the report counts IR instructions");
    assert!(
        instructions > 3 * 6_000,
        "the program is too small to be split into several parts ({instructions} instructions)"
    );
    let (four, _, _) = build("4", "four", "exe");
    let (twelve, _, _) = build("12", "twelve", "exe");
    assert!(
        one == four && one == twelve,
        "the executable depends on the number of cores"
    );
    let status = Command::new(&exe).status().expect("run the program");
    assert!(
        status.success(),
        "the program built in parts did not run correctly"
    );
    let (shared_one, _, _) = build("1", "shared-one", "shared");
    let (shared_four, _, _) = build("4", "shared-four", "shared");
    assert!(
        shared_one == shared_four,
        "the shared library depends on the number of cores"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A rebuild takes every unchanged part from the shared cache,
/// and what it links is the same bytes a build without the cache makes. The
/// cache stays within its limit, and `code cache clean` empties it.
#[test]
fn a_rebuild_takes_unchanged_parts_from_the_cache() {
    let dir = temp_dir("build-cache");
    let cache = dir.join("cache");
    let src = dir.join("large.code");
    fs::write(&src, large_program(120)).expect("write the program");
    let code = |args: &[&str], env: &[(&str, &str)]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_code"));
        cmd.args(args)
            .env("CODE_CACHE_DIR", &cache)
            .env_remove("CODE_CACHE");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let output = cmd.output().expect("spawn code");
        assert!(
            output.status.success(),
            "code {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let build = |out: &str, env: &[(&str, &str)]| {
        let artifact = dir.join(out);
        let (_, report) = code(
            &[
                "build",
                src.to_str().unwrap(),
                "--release",
                "--timings",
                "-o",
                artifact.to_str().unwrap(),
            ],
            env,
        );
        let line = report
            .lines()
            .find(|l| l.starts_with("parts: "))
            .unwrap_or_else(|| panic!("no parts line in:\n{report}"))
            .to_string();
        (fs::read(&artifact).expect("read the artifact"), line)
    };
    let parts_and_hits = |line: &str| -> (usize, usize) {
        let numbers: Vec<usize> = line
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect();
        (numbers[0], numbers[1])
    };
    let (first, line) = build("first", &[]);
    let (parts, hits) = parts_and_hits(&line);
    assert!(parts > 1 && hits == 0, "a cold build: {line}");
    let (second, line) = build("second", &[]);
    assert_eq!(
        parts_and_hits(&line),
        (parts, parts),
        "a rebuild of the same program: {line}"
    );
    let (without, _) = build("without", &[("CODE_CACHE", "0")]);
    assert!(
        first == second && first == without,
        "the cache changed what was built"
    );

    let (listed, _) = code(&["cache"], &[]);
    assert!(
        listed.contains("entries") && !listed.contains(" 0 entries"),
        "code cache: {listed}"
    );
    // Over its limit, the cache trims itself at the end of a build.
    build("trimmed", &[("CODE_CACHE_LIMIT", "1")]);
    let objects = fs::read_dir(cache.join("objects"))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(objects, 0, "a cache over its limit kept {objects} objects");
    code(&["cache", "clean"], &[]);
    assert!(!cache.exists(), "code cache clean left {}", cache.display());
    let _ = fs::remove_dir_all(&dir);
}
