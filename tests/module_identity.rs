// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `link "math" as math` — a module named, not a file.
//!
//! A local registry stands in for a release: a directory laid out as
//! `releases/download/v<version>/`, reached through `CODE_MODULE_RELEASE`
//! and `file://`, carrying each module's `.so`, its native archive and the
//! module JSON that names both (`<platform>` and `<platform>-static`, e.g.
//! `linux-x86_64-static`, as `publish-modules.yml` writes it). `code install` from there pins both;
//! then one unchanged source builds:
//!
//! - as a native executable, linking the archives in — and runs with every
//!   `.so` taken away;
//! - with `--link dynamic`, opening the `.so`s;
//! - interpreted, which always opens the `.so`s;
//!
//! all with the same answers. And the failures say what is wrong: a
//! tampered archive, a lock pinned before archives existed, a browser build
//! with no browser half installed. A literal `.so` path stays what it says.
#![cfg(all(feature = "llvm", feature = "install"))]
#[path = "support/modules.rs"]
mod modules;
#[path = "support/registry.rs"]
mod registry;
use registry::{platform, publish, VERSION};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const PROGRAM: &str = r#"
link "math" as math
link "strings" as text
link "console.so" as term
send Floor { value = 3.7 } to math get f
send Upper { value = "abc" } to text get u
send Print { value = "$f.value $u.value" } to term
"#;

const PASSED_ON: &str = r#"
link "strings" as text
link "console.so" as term

Pass { what ∈ Any } =>
    send what to text get r
    if r ∈ Exception, return Said { value = r.message }
    return Said { value = r.value }

loop what over [
    Upper { value = "abc" }
    Upper { value = "abc", more = 1 }
    Upper {}
    Upper { value = 5 }
    Nobody { value = 5 }
]
    send Pass { what = what } to this get said
    send Print { value = said.value } to term
"#;

fn code(project: &Path, registry: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_code"))
        .args(args)
        .current_dir(project)
        .env("CODE_MODULE_RELEASE", registry::release(registry))
        .env_remove("CODE_LINK")
        .output()
        .unwrap()
}

fn ok(out: Output, what: &str) -> String {
    assert!(
        out.status.success(),
        "{what}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn err(out: Output, what: &str) -> String {
    assert!(!out.status.success(), "{what} should fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn installed(project: &Path, name: &str, ext: &str) -> PathBuf {
    project.join(format!(
        ".code/modules/{name}/{VERSION}/{name}-{}.{ext}",
        platform()
    ))
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "native module archives are built on Linux only (scripts/build-module-static.sh)"
)]
fn one_source_links_static_or_dynamic_by_build() {
    let root = std::env::temp_dir().join(format!("code-module-identity-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (registry, project) = (root.join("registry"), root.join("project"));
    fs::create_dir_all(project.join(".code")).unwrap();
    publish(&registry, "math");
    publish(&registry, "strings");
    for name in ["math", "strings"] {
        ok(
            code(&project, &registry, &["install", name]),
            &format!("install {name}"),
        );
    }
    modules::place(modules::build_so("console"), project.join("console.so")).unwrap();
    let lock = fs::read_to_string(project.join(".code/lock.json")).unwrap();
    assert_eq!(lock.matches("\"static_archive\"").count(), 2, "{lock}");
    assert!(
        installed(&project, "math", "a.libs").is_file(),
        "link flags beside the archive"
    );
    fs::write(project.join("main.code"), PROGRAM).unwrap();

    // An executable links the archives in, and needs no `.so` to run.
    ok(
        code(&project, &registry, &["build", "main.code", "-o", "static"]),
        "static build",
    );
    let hidden: Vec<(PathBuf, PathBuf)> = ["math", "strings"]
        .iter()
        .map(|n| {
            let so = installed(&project, n, "so");
            (so.clone(), so.with_extension("so.hidden"))
        })
        .collect();
    for (so, away) in &hidden {
        fs::rename(so, away).unwrap();
    }
    let linked_in = ok(
        Command::new(project.join("static")).output().unwrap(),
        "static run",
    );
    for (so, away) in &hidden {
        fs::rename(away, so).unwrap();
    }

    // The same source, opened beside the program; and interpreted.
    ok(
        code(
            &project,
            &registry,
            &["build", "main.code", "--link", "dynamic", "-o", "dynamic"],
        ),
        "dynamic build",
    );
    let opened = ok(
        Command::new(project.join("dynamic")).output().unwrap(),
        "dynamic run",
    );
    let interpreted = ok(
        code(&project, &registry, &["run", "--interpret", "main.code"]),
        "interpret",
    );
    assert_eq!(linked_in, "3 ABC\n");
    assert_eq!(opened, linked_in);
    assert_eq!(interpreted, linked_in);

    // What is passed on as it came is held to the module's contract, however
    // the module is reached.
    fs::write(project.join("pass.code"), PASSED_ON).unwrap();
    let mut said = vec![ok(
        code(&project, &registry, &["run", "--interpret", "pass.code"]),
        "interpret what is passed on",
    )];
    for link in ["static", "dynamic"] {
        ok(
            code(
                &project,
                &registry,
                &["build", "pass.code", "--link", link, "-o", "pass"],
            ),
            link,
        );
        said.push(ok(
            Command::new(project.join("pass")).output().unwrap(),
            "run what is passed on",
        ));
    }
    for said in said {
        assert_eq!(
            said,
            "ABC\n\
             'Upper' of module 'strings' takes no field 'more'\n\
             'Upper' of module 'strings' takes 'value' ∈ String, and the particle has none\n\
             'Upper' of module 'strings' takes 'value' ∈ String, and the number it is given is not one\n\
             'Nobody' got no answer from text\n"
        );
    }

    // Linked in by a file the program links, not by the program itself.
    fs::write(
        project.join("rounding.code"),
        "link \"math\" as math\n\nDown { value ∈ Number } =>\n    send Floor { value = value } to math get f\n    return Whole { value = f.value }\n",
    )
    .unwrap();
    fs::write(
        project.join("inside.code"),
        "link \"rounding\" as rounding\n\nsend Down { value = 2.5 } to rounding get down\nassert down.value = 2\n",
    )
    .unwrap();
    ok(
        code(
            &project,
            &registry,
            &["build", "inside.code", "-o", "inside"],
        ),
        "a module linked by a linked file",
    );
    ok(
        Command::new(project.join("inside")).output().unwrap(),
        "a module linked by a linked file, run",
    );

    // A literal path is what it says, in any build.
    fs::write(
        project.join("literal.code"),
        "link \"math.so\" as m\nsend Floor { value = 1.5 } to m get f\nassert f.value = 1\n",
    )
    .unwrap();
    ok(
        code(
            &project,
            &registry,
            &["build", "literal.code", "-o", "literal"],
        ),
        "literal build",
    );
    let literal = Command::new("ldd")
        .arg(project.join("literal"))
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&literal.stdout).is_empty());

    // Tampered: the archive no longer matches its pin.
    let archive = installed(&project, "math", "a");
    let original = fs::read(&archive).unwrap();
    let mut changed = original.clone();
    changed.push(0);
    fs::write(&archive, &changed).unwrap();
    let tampered = err(
        code(&project, &registry, &["build", "main.code", "-o", "x"]),
        "tampered",
    );
    assert!(tampered.contains("does not match the sha256"), "{tampered}");
    fs::write(&archive, &original).unwrap();

    // A lock pinned before releases carried archives: say so, don't fall back.
    let old: String = lock
        .lines()
        .scan(0, |skip, line| {
            if line.contains("\"static_archive\"") {
                *skip = 1;
            }
            let keep = *skip == 0;
            if *skip > 0 && line.trim_start().starts_with('}') {
                *skip = 0;
            }
            Some(keep.then(|| line.to_string()))
        })
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    let old = old
        .replace(",\n    }", "\n    }")
        .replace("\"global\": false,\n", "\"global\": false\n");
    fs::write(project.join(".code/lock.json"), &old).unwrap();
    let before = err(
        code(&project, &registry, &["build", "main.code", "-o", "x"]),
        "old lock",
    );
    assert!(before.contains("links it as a native archive"), "{before}");
    assert!(before.contains("--link dynamic"), "{before}");
    ok(
        code(
            &project,
            &registry,
            &["build", "main.code", "--link", "dynamic", "-o", "y"],
        ),
        "old lock, dynamic",
    );
    fs::write(project.join(".code/lock.json"), &lock).unwrap();

    // A browser build wants the browser half, and none is installed.
    let page = err(
        code(
            &project,
            &registry,
            &["build", "main.code", "--target", "wasm", "-o", "p.wasm"],
        ),
        "wasm",
    );
    assert!(page.contains("wasm32"), "{page}");
}

/// A module installed for the whole account is described by the lock of the
/// project, which is found from a folder inside it too, where the program is
/// named without a path.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "native module archives are built on Linux only (scripts/build-module-static.sh)"
)]
fn a_global_module_is_known_from_a_folder_of_the_project() {
    let root = std::env::temp_dir().join(format!("code-module-global-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (registry, project, home) = (
        root.join("registry"),
        root.join("project"),
        root.join("home"),
    );
    fs::create_dir_all(project.join(".code")).unwrap();
    fs::create_dir_all(project.join("inner")).unwrap();
    fs::create_dir_all(&home).unwrap();
    publish(&registry, "math");
    let code = |within: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_code"))
            .args(args)
            .current_dir(within)
            .env("HOME", &home)
            .env("CODE_MODULE_RELEASE", registry::release(&registry))
            .env_remove("CODE_LINK")
            .output()
            .unwrap()
    };
    let said = ok(
        code(&project, &["install", "math", "--global"]),
        "install math --global",
    );
    assert!(said.contains("link \"math\" as <alias>"), "{said}");
    fs::write(
        project.join("inner/main.code"),
        "link \"math\" as math\nsend Floor { value = 3.7 } to math get floor\nassert floor.value = 3\n",
    )
    .unwrap();
    for (within, file) in [
        (project.clone(), "inner/main.code"),
        (project.join("inner"), "main.code"),
    ] {
        ok(code(&within, &["run", file]), file);
        ok(code(&within, &["test", file]), file);
    }
    let _ = fs::remove_dir_all(&root);
}

/// A release has no archives for macOS and Windows, so a plain build there
/// opens the library beside it.
#[test]
#[cfg_attr(target_os = "linux", ignore = "archives are published for Linux")]
fn a_build_opens_the_library_where_no_archive_is_published() {
    let root = std::env::temp_dir().join(format!("code-module-opened-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".code")).unwrap();
    modules::place(modules::build_so("math"), root.join("math.so")).unwrap();
    fs::write(
        root.join("main.code"),
        "link \"math\" as math\nsend Floor { value = 3.7 } to math get floor\nsend Exit { code = floor.value } to core\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_code"))
        .args(["build", "main.code", "-o", "opened"])
        .current_dir(&root)
        .env_remove("CODE_LINK")
        .output()
        .unwrap();
    ok(out, "a plain build");
    let built = ["opened", "opened.exe"]
        .map(|name| root.join(name))
        .into_iter()
        .find(|path| path.is_file())
        .expect("the program is there");
    let ran = Command::new(built).current_dir(&root).output().unwrap();
    assert_eq!(ran.status.code(), Some(3), "{ran:?}");
    let _ = fs::remove_dir_all(&root);
}
