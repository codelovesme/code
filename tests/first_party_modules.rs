// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! One list of first-party modules, in three places that must agree.
//!
//! `code install <name>` used to ask a `modules-index.json` served from the
//! Pages site which modules exist and what their latest version was. Once one
//! `v*` tag started releasing the CLI and every module together (see
//! `one_version.rs`), that index had nothing left to answer — a name plus the
//! binary's own version already *is* the address — and it went. What replaced
//! it is a list compiled into the binary, `module_install::FIRST_PARTY`.
//!
//! A hand-maintained list is exactly what the index was, though, and the index
//! ended its life missing two of the six modules: `env` and `http_server` were
//! written, built and published without anyone editing it, so `code install
//! env` answered "unknown module". So the list is held here to the two other
//! places that enumerate the same set — the `crates/modules/` directory, which
//! is the ground truth, and the release plan (`scripts/module-hashes.sh`,
//! which every matrix in the publish workflow takes its modules from), which
//! decides what actually reaches a release.
//!
//! The failure this stops is never a broken build; it is a module that exists
//! and cannot be installed.

#[path = "support/modules.rs"]
mod modules;
use std::fs;
use std::path::{Path, PathBuf};

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// Every directory under `crates/modules/` that is a crate — the modules that
/// exist, found rather than listed.
fn modules_on_disk() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(repo("crates/modules"))
        .expect("read crates/modules")
        .map(|entry| entry.expect("read crates/modules entry").path())
        .filter(|path| path.join("Cargo.toml").is_file())
        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// Every `module:` matrix in the publish workflow, with the job it belongs
/// to.
fn workflow_matrices() -> Vec<(String, String)> {
    let text = fs::read_to_string(repo(".github/workflows/publish-modules.yml"))
        .expect("read publish-modules.yml");
    let mut job = String::new();
    let mut found = Vec::new();
    for line in text.lines() {
        // A job header is the only thing indented exactly two spaces and
        // ending in a colon — enough to say which job a matrix belongs to.
        if let Some(name) = line.strip_prefix("  ") {
            if !name.starts_with(' ') && name.ends_with(':') && !name.contains(' ') {
                job = name.trim_end_matches(':').to_owned();
            }
        }
        if let Some(rest) = line.trim().strip_prefix("module: ") {
            found.push((job.clone(), rest.to_owned()));
        }
    }
    found
}

/// What `scripts/module-hashes.sh` plans a release from: each module's name
/// and whether it has a browser half.
fn release_plan() -> Vec<(String, bool)> {
    let output = modules::script("module-hashes.sh")
        .output()
        .expect("run scripts/module-hashes.sh");
    assert!(
        output.status.success(),
        "scripts/module-hashes.sh failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut plan: Vec<(String, bool)> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(
                fields.len(),
                3,
                "unexpected line from module-hashes.sh: {line}"
            );
            (fields[0].to_owned(), fields[2] == "1")
        })
        .collect();
    plan.sort();
    plan
}

#[test]
fn the_compiled_in_list_is_every_module_in_the_tree() {
    let mut listed: Vec<String> = code::module_install::FIRST_PARTY
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    listed.sort();

    assert_eq!(
        listed,
        modules_on_disk(),
        "`module_install::FIRST_PARTY` and `crates/modules/` disagree. A module \
         missing from the list cannot be installed by name; a name in the list \
         with no module behind it resolves to a 404. Add it in both."
    );
}

#[test]
fn the_release_plan_covers_every_module() {
    let plan = release_plan();
    let names: Vec<String> = plan.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(
        names,
        modules_on_disk(),
        "scripts/module-hashes.sh and `crates/modules/` disagree — a module the \
         release plan does not list is never built, reused, dogfooded or \
         attached to the release, so installing it by name fails."
    );

    // The browser's half: a module whose source has wasm32 code is a browser
    // module, and the plan is what sends it to the wasm32 build. That is how
    // `media` shipped in 2.6.0 with no `media-wasm32.a` — back when the wasm32
    // list was typed out by hand, a module missing from it still passed.
    // Read from the source, not from `page.mjs`: `math` has no page half.
    for (name, wasm) in &plan {
        let source = repo("crates/modules").join(name).join("src/lib.rs");
        let has = fs::read_to_string(&source)
            .unwrap_or_default()
            .contains("target_arch = \"wasm32\"");
        assert_eq!(
            *wasm,
            has,
            "the release plan says {name} {} a browser half, but crates/modules/{name}/src/lib.rs {}",
            if *wasm { "has" } else { "has no" },
            if has { "has wasm32 code" } else { "has none" }
        );
    }
}

#[test]
fn the_publish_workflow_takes_its_modules_from_the_plan() {
    // Every matrix comes from `plan`, which lists crates/modules/ itself. A
    // module list typed into the workflow is the drift this file exists to
    // stop: it is how `env` and `http_server` once shipped uninstallable.
    let expected = [
        ("build-native", "build"),
        ("build-wasm32", "build_wasm"),
        ("reuse", "reuse"),
        ("dogfood", "all"),
    ];
    let matrices = workflow_matrices();
    for (job, output) in expected {
        let want = format!("${{{{ fromJSON(needs.plan.outputs.{output}) }}}}");
        assert!(
            matrices.iter().any(|(j, m)| j == job && *m == want),
            "publish-modules.yml's `{job}` job should take `module: {want}`; found {:?}",
            matrices
                .iter()
                .filter(|(j, _)| j == job)
                .collect::<Vec<_>>()
        );
    }
    for (job, matrix) in &matrices {
        assert!(
            matrix.starts_with("${{ fromJSON(needs.plan.outputs."),
            "publish-modules.yml's `{job}` job lists its modules by hand ({matrix}); \
             take them from the `plan` job instead"
        );
    }
}

/// Every module whose dispatch answers `Config` is released with `"setup":
/// "Config"`: that line is how euglena knows a manifest's `config` block has
/// somewhere to go. `mqtt` and `ntfy` shipped without it for weeks — each
/// release was refused as "stateless" by any app configuring it, so the apps
/// pinned hand-built copies instead, and nothing said why.
#[test]
fn every_module_taking_config_is_released_with_setup() {
    let text = fs::read_to_string(repo(".github/workflows/publish-modules.yml"))
        .expect("read publish-modules.yml");
    let at = text
        .find("case \"$m\" in\n              http_server) setup=")
        .expect("the setup case in publish-modules.yml");
    let block = &text[at..at + text[at..].find("esac").expect("end of the setup case")];
    let listed: Vec<&str> = block
        .lines()
        .filter(|l| l.contains("setup='\"setup\""))
        .flat_map(|l| l.trim().split(')').next().unwrap_or("").split('|'))
        .collect();
    for name in modules_on_disk() {
        let src = repo(&format!("crates/modules/{name}/src"));
        let takes_config = fs::read_dir(&src).into_iter().flatten().flatten().any(|e| {
            fs::read_to_string(e.path()).is_ok_and(|code| code.contains("Some(\"Config\")"))
        });
        if !takes_config {
            continue;
        }
        let covered = listed
            .iter()
            .any(|p| *p == name || (p.starts_with('*') && name.ends_with(&p[1..])));
        assert!(
            covered,
            "`{name}` answers Config but publish-modules.yml releases it without `\"setup\": \"Config\"` — add it to the setup case"
        );
    }
}
