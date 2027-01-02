// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Exercises `Environment::provide_module` + `interpreter::run_with`
//! directly against a hand-built `Program` — the `NativeFormat::JsBridge`
//! path `crates/code-wasm` uses, standing a plain Rust closure in for what
//! would really be a JS callback. Built by hand rather than through
//! `loader::load` because producing a `JsBridge`-formatted `ImportNative` is
//! `crates/code-wasm`'s own resolver's job, not `loader.rs`'s (see
//! `ast::NativeFormat::JsBridge`'s doc comment) — the root crate has no
//! resolver that ever emits one.

use std::rc::Rc;

use code::ast::{EmitResult, EmitTarget, Expr, FieldKey, NativeFormat, Program, Stmt};
use code::interpreter::{self, Environment};
use code::value::Value;

fn link_stmt(path: &str, alias: &str) -> Stmt {
    Stmt::ImportNative {
        alias: alias.to_string(),
        path: path.to_string(),
        format: NativeFormat::JsBridge,
        module: 1,
        opens: true,
        new: false,
        uses: Vec::new(),
    }
}

/// What a module here answers that has nothing to tell.
fn done() -> Value {
    let class = ("_class".to_string(), Value::Str("Done".into()));
    Value::Object(Rc::new(vec![class].into()))
}

fn doubler_module(env: &mut Environment, name: &str) {
    env.provide_module(
        name,
        Value::Object(Rc::new(
            vec![("answer".to_string(), Value::Number(42.0))].into(),
        )),
        Rc::new(|particle: &Value| {
            let Value::Object(fields) = particle else {
                return Ok(Value::Null);
            };
            match fields.iter().find(|(k, _)| k == "value") {
                Some((_, Value::Number(n))) => Ok(Value::Number(n * 2.0)),
                _ => Ok(Value::Null),
            }
        }),
    );
}

/// `Double { value = n }` — the emitted particle these tests send.
///
/// A particle and not a bare `Expr::Number`: the JsBridge contract is
/// `dispatch(particleJson)`, and `send` refuses a
/// non-particle *before* any target is chosen (see `check_emittable`), so the
/// shortcut stopped working. Sending a real particle is what a JS module
/// receives anyway.
fn double_particle(n: f64) -> Expr {
    Expr::Object(
        vec![
            (
                FieldKey::Literal("_class".to_string()),
                Expr::Str("Double".to_string()),
            ),
            (FieldKey::Literal("value".to_string()), Expr::Number(n)),
        ]
        .into(),
    )
}

#[test]
fn dispatches_through_a_provided_closure() {
    let mut env = Environment::default();
    doubler_module(&mut env, "m");

    let program = Program {
        statements: vec![
            link_stmt("m", "m"),
            Stmt::Send {
                particle: double_particle(21.0),
                target: EmitTarget::Module("m".to_string()),
                result: Some(EmitResult::Whole("n".to_string())),
                asked: false,
                span: None,
            },
            Stmt::Assert(Expr::Binary(
                Box::new(Expr::Ident("n".to_string())),
                code::ast::BinOp::Eq,
                Box::new(Expr::Number(42.0)),
            )),
        ],
        // Hand-built: no source text, so no runtime error locations.
        ..Default::default()
    };

    let result = interpreter::run_with(&program, env).expect("program should run");
    assert_eq!(result.get("n"), Some(Value::Number(42.0)));
    // The alias itself is bound to whatever `vars` `provide_module` was
    // given — ordinary field access, exactly like a `.so`'s exported
    // variables.
    assert_eq!(
        result.get("m"),
        Some(Value::Object(Rc::new(
            vec![("answer".to_string(), Value::Number(42.0))].into()
        )))
    );
}

#[test]
fn link_as_can_rename_a_provided_module() {
    // The host provides it under "m"; the script is free to bind it under a
    // different name entirely — `path`/`alias` are as decoupled here as a
    // `.so`'s file path and its `as` alias always are.
    let mut env = Environment::default();
    doubler_module(&mut env, "m");

    let program = Program {
        statements: vec![
            link_stmt("m", "renamed"),
            Stmt::Send {
                particle: double_particle(10.0),
                target: EmitTarget::Module("renamed".to_string()),
                result: Some(EmitResult::Whole("n".to_string())),
                asked: false,
                span: None,
            },
        ],
        // Hand-built: no source text, so no runtime error locations.
        ..Default::default()
    };

    let result = interpreter::run_with(&program, env).expect("program should run");
    assert_eq!(result.get("n"), Some(Value::Number(20.0)));
    assert_eq!(result.get("m"), None, "the host's own name is never bound");
}

#[test]
fn a_jsbridge_link_with_no_provided_module_is_a_clear_error() {
    let env = Environment::default();
    let program = Program {
        statements: vec![link_stmt("missing", "missing")],
        ..Default::default()
    };

    let err = interpreter::run_with(&program, env).expect_err("should fail: never provided");
    assert!(
        err.contains("missing"),
        "error should name the alias, got: {err}"
    );
}

#[test]
fn emit_to_an_unlinked_alias_is_a_clear_error() {
    // No `link` statement at all — mirrors `EmitTarget::Module`'s own
    // "no linked module named" check, independent of the `ImportNative`
    // presence check above.
    let env = Environment::default();
    let program = Program {
        statements: vec![Stmt::Send {
            // A real particle: `send` checks that before it
            // looks at the target at all, so a non-particle here would report
            // *that* and never reach the alias lookup this test is about.
            particle: double_particle(1.0),
            target: EmitTarget::Module("nope".to_string()),
            result: None,
            asked: false,
            span: None,
        }],
        ..Default::default()
    };

    let err = interpreter::run_with(&program, env).expect_err("should fail: never linked");
    assert!(
        err.contains("nope"),
        "error should name the alias, got: {err}"
    );
}

#[test]
fn callbacks_inspect_only_live_lexical_bindings() {
    let env = Rc::new(Environment::default());
    let weak = Rc::downgrade(&env);
    env.provide_module(
        "probe",
        Value::Null,
        Rc::new(move |_| {
            let env = weak.upgrade().unwrap();
            assert_eq!(env.get("future"), None);
            assert_eq!(env.get("local"), Some(Value::Number(3.0)));
            assert_eq!(env.get("item"), Some(Value::Number(2.0)));
            Ok(done())
        }),
    );
    let lexed = code::lexer::tokenize(
        "link \"probe\" as probe\nloop item over [2]\n    if true\n        local = item + 1\n        send Inspect to probe\nfuture = 4\n",
    )
    .unwrap();
    let mut program = code::parser::parse(&lexed).unwrap();
    program.statements[0] = link_stmt("probe", "probe");
    interpreter::prepare(&program, &env).unwrap();
    assert_eq!(env.get("local"), None);
    assert_eq!(env.get("item"), None);
    assert_eq!(env.get("future"), Some(Value::Number(4.0)));
}

#[test]
fn a_host_replacing_a_numeric_binding_takes_the_checked_path() {
    let env = Rc::new(Environment::default());
    let weak = Rc::downgrade(&env);
    env.provide_module(
        "probe",
        Value::Null,
        Rc::new(move |_| {
            let env = weak.upgrade().unwrap();
            assert_eq!(env.get("counter"), Some(Value::Number(1.0)));
            env.link_module("counter", Value::Null, Rc::new(|_| Ok(Value::Null)));
            Ok(done())
        }),
    );
    let lexed = code::lexer::tokenize(
        "link \"probe\" as probe\ncounter = 1\nbefore = counter + 1\nassert before = 2\nsend Replace to probe\nassert counter = null\nafter = counter + 1\n",
    )
    .unwrap();
    let mut program = code::parser::parse(&lexed).unwrap();
    program.statements[0] = link_stmt("probe", "probe");
    let error = interpreter::prepare(&program, &env).unwrap_err();
    assert_eq!(error, "cannot apply '+' to a null and a number");
    assert_eq!(env.get("counter"), Some(Value::Null));
}

#[test]
fn compact_numeric_code_resumes_after_a_callback_changes_a_slot() {
    let env = Rc::new(Environment::default());
    let weak = Rc::downgrade(&env);
    env.provide_module(
        "probe",
        Value::Null,
        Rc::new(move |_| {
            let env = weak.upgrade().unwrap();
            assert_eq!(env.get("counter"), Some(Value::Number(1.0)));
            assert_eq!(env.get("local"), Some(Value::Number(2.0)));
            env.link_module("counter", Value::Null, Rc::new(|_| Ok(Value::Null)));
            Ok(done())
        }),
    );
    let lexed = code::lexer::tokenize(
        "link \"probe\" as probe\ncounter = 1\nloop\n    local = counter + 1\n    send Replace to probe\n    if counter = 1\n        assert false\n    local = counter + 1\n    break\n",
    )
    .unwrap();
    let mut program = code::parser::parse(&lexed).unwrap();
    program.statements[0] = link_stmt("probe", "probe");
    let error = interpreter::prepare(&program, &env).unwrap_err();
    assert_eq!(error, "cannot apply '+' to a null and a number");
    assert_eq!(env.get("counter"), Some(Value::Null));
    assert_eq!(env.get("local"), None);
}

#[test]
fn numeric_writes_fall_back_without_losing_the_destination_or_operand_order() {
    for shared in [false, true] {
        for (expression, replacement, expected) in [
            (
                "counter + 1",
                Value::Null,
                Err("cannot apply '+' to a null and a number"),
            ),
            (
                "1 + counter",
                Value::Str("changed".into()),
                Ok(Value::Str("1changed".into())),
            ),
            (
                "counter + 1",
                Value::Str("changed".into()),
                Ok(Value::Str("changed1".into())),
            ),
            (
                "2 * (counter + 1)",
                Value::Null,
                Err("cannot apply '+' to a null and a number"),
            ),
            (
                "(counter + 1) * 2",
                Value::Null,
                Err("cannot apply '+' to a null and a number"),
            ),
            (
                "(1 + 2) * counter",
                Value::Null,
                Err("cannot apply '*' to a number and a null"),
            ),
            (
                "(1 + 2) + counter",
                Value::Str("changed".into()),
                Ok(Value::Str("3changed".into())),
            ),
            ("counter / 0", Value::Number(1.0), Err("division by zero")),
        ] {
            let env = Rc::new(Environment::default());
            let weak = Rc::downgrade(&env);
            env.provide_module(
                "probe",
                Value::Null,
                Rc::new(move |_| {
                    weak.upgrade().unwrap().link_module(
                        "counter",
                        replacement.clone(),
                        Rc::new(|_| Ok(Value::Null)),
                    );
                    Ok(done())
                }),
            );
            let observer = if shared {
                "ObserveCounter => return CounterValue { value = counter }\n"
            } else {
                ""
            };
            let source = format!(
            "link \"probe\" as probe\ncounter = 1\n{observer}destination = 99\nloop\n    send Replace to probe\n    destination = {expression}\n    break\n"
        );
            let mut program =
                code::parser::parse(&code::lexer::tokenize(&source).unwrap()).unwrap();
            program.statements[0] = link_stmt("probe", "probe");
            let result = interpreter::prepare(&program, &env);
            match expected {
                Ok(value) => {
                    result.unwrap();
                    assert_eq!(env.get("destination"), Some(value), "{expression}");
                }
                Err(message) => {
                    assert_eq!(result.unwrap_err(), message, "{expression}");
                    assert_eq!(
                        env.get("destination"),
                        Some(Value::Number(99.0)),
                        "{expression}"
                    );
                }
            }
        }
    }
}

#[test]
fn numeric_index_reads_guard_host_replacements_and_resume_at_the_next_action() {
    for (binding, replacement, expected) in [
        (
            "items",
            Value::Array(Rc::new(vec![Value::Number(7.0)])),
            Ok(Value::Number(22.0)),
        ),
        (
            "items",
            Value::Array(Rc::new(vec![Value::Null])),
            Err("cannot apply '*' to a null and a number"),
        ),
        (
            "items",
            Value::Null,
            Err("cannot index a null — '[]' requires an array, an object or a string"),
        ),
        (
            "index",
            Value::Number(-1.0),
            Err("cannot apply '*' to a null and a number"),
        ),
        (
            "index",
            Value::Number(0.5),
            Err("cannot read that element — an index is a whole number, and 0.5 is not one (round it with Floor, Ceil or Round of the math module)"),
        ),
        (
            "index",
            Value::Number(2.0),
            Err("cannot apply '*' to a null and a number"),
        ),
        (
            "index",
            Value::Number(f64::NAN),
            Err("cannot read that element — an index is a whole number, and NaN is not one (round it with Floor, Ceil or Round of the math module)"),
        ),
        (
            "index",
            Value::Number(f64::INFINITY),
            Err("cannot read that element — an index is a whole number, and inf is not one (round it with Floor, Ceil or Round of the math module)"),
        ),
        (
            "index",
            Value::Str("wrong".into()),
            Err("cannot read an element of an array by a string — an index is a number"),
        ),
    ] {
        let env = Rc::new(Environment::default());
        let weak = Rc::downgrade(&env);
        env.provide_module(
            "probe",
            Value::Null,
            Rc::new(move |_| {
                weak.upgrade().unwrap().link_module(
                    binding,
                    replacement.clone(),
                    Rc::new(|_| Ok(Value::Null)),
                );
                Ok(done())
            }),
        );
        let source = "link \"probe\" as probe\nitems = [2, 4]\nindex = 0\ndestination = 99\nloop\n    send Replace to probe\n    destination = items[index] * 3 + 1\n    break\nassert destination = 22\n";
        let mut program = code::parser::parse(&code::lexer::tokenize(source).unwrap()).unwrap();
        program.statements[0] = link_stmt("probe", "probe");
        let result = interpreter::prepare(&program, &env);
        match expected {
            Ok(value) => {
                result.unwrap();
                assert_eq!(env.get("destination"), Some(value));
            }
            Err(message) => {
                assert_eq!(result.unwrap_err(), message);
                assert_eq!(env.get("destination"), Some(Value::Number(99.0)));
            }
        }
    }
}

#[test]
fn numeric_index_reads_preserve_string_addition_on_the_fallback_path() {
    for (expression, replacement, expected) in [
        (
            "items[index] + 1",
            Value::Array(Rc::new(vec![Value::Str("changed".into())])),
            "changed1",
        ),
        (
            "1 + items[index]",
            Value::Array(Rc::new(vec![Value::Str("changed".into())])),
            "1changed",
        ),
        ("items[index] + 1", Value::Str("x".into()), "x1"),
        // A late failed guard must evaluate the complete generic expression
        // with its own temporaries, including the original operand order.
        (
            "1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 + items[index] + 10",
            Value::Array(Rc::new(vec![Value::Str("changed".into())])),
            "45changed10",
        ),
        (
            "items[index] + 1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 + 10",
            Value::Array(Rc::new(vec![Value::Str("changed".into())])),
            "changed12345678910",
        ),
    ] {
        let env = Rc::new(Environment::default());
        let weak = Rc::downgrade(&env);
        env.provide_module(
            "probe",
            Value::Null,
            Rc::new(move |_| {
                weak.upgrade().unwrap().link_module(
                    "items",
                    replacement.clone(),
                    Rc::new(|_| Ok(Value::Null)),
                );
                Ok(done())
            }),
        );
        let source = format!("link \"probe\" as probe\nitems = [2]\nindex = 0\ndestination = 99\nloop\n    send Replace to probe\n    destination = {expression}\n    break\n");
        let mut program = code::parser::parse(&code::lexer::tokenize(&source).unwrap()).unwrap();
        program.statements[0] = link_stmt("probe", "probe");
        interpreter::prepare(&program, &env).unwrap();
        assert_eq!(env.get("destination"), Some(Value::Str(expected.into())));
    }
}
