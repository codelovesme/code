// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! A module somebody else publishes installs by name: `code install` finds it
//! in the community index, takes only the manifest that was reviewed, and the
//! lock says where it came from. The index and the release are on disk.
#![cfg(feature = "install")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let root =
            std::env::temp_dir().join(format!("code-community-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("project/.code")).unwrap();
        World(root)
    }

    /// The manifest of `greet` `version`, whose asset is `asset`; its URL.
    fn publish(&self, version: &str, asset: &str) -> String {
        let dir = self.0.join(version);
        fs::create_dir_all(&dir).unwrap();
        let bytes = dir.join("bytes");
        fs::write(&bytes, version).unwrap();
        let sha256 = code::module_install::sha256_of(&bytes).unwrap();
        if !asset.contains('/') {
            fs::rename(&bytes, dir.join(asset)).unwrap();
        }
        let platform = code::module_install::current_platform();
        let manifest = serde_json::json!({
            "name": "greet", "version": version, "abi_version": 2, "handlers": ["Greet"],
            "platforms": { platform: { "asset": asset, "sha256": sha256 } },
        });
        fs::write(dir.join("greet.json"), manifest.to_string()).unwrap();
        file_url(&dir.join("greet.json"))
    }

    /// The index lists the module at `manifest`, as it is now.
    fn list(&self, version: &str, manifest: &str) {
        let sha256 =
            code::module_install::sha256_of(&self.0.join(version).join("greet.json")).unwrap();
        let index = serde_json::json!({
            "modules": { "greet": { "manifest": manifest, "sha256": sha256, "version": version } },
        });
        fs::write(self.0.join("index.json"), index.to_string()).unwrap();
    }

    fn code(&self, args: &[&str]) -> (bool, String) {
        let out: Output = Command::new(env!("CARGO_BIN_EXE_code"))
            .args(args)
            .current_dir(self.0.join("project"))
            .env("HOME", &self.0)
            .env("CODE_COMMUNITY_INDEX", file_url(&self.0.join("index.json")))
            .output()
            .unwrap();
        let said = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }

    fn lock(&self) -> serde_json::Value {
        let text = fs::read_to_string(self.0.join("project/.code/lock.json")).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["modules"]["greet"].clone()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file_url(path: &Path) -> String {
    let path = path.display().to_string().replace('\\', "/");
    format!(
        "file://{}{path}",
        if path.starts_with('/') { "" } else { "/" }
    )
}

#[test]
fn a_name_in_the_index_installs_upgrades_and_is_locked() {
    let world = World::new("name");
    let first = world.publish("1.0.0", "greet-1.so");
    world.list("1.0.0", &first);

    let (ok, said) = world.code(&["install", "greet"]);
    assert!(
        ok && said.contains(&format!("a community module, from {first}")),
        "{said}"
    );
    let lock = world.lock();
    assert_eq!(lock["source"], first.as_str());
    assert_eq!(lock["community"], true);
    assert_eq!(lock["sha256"].as_str().unwrap().len(), 64);

    // A newer one is listed: what is locked stays, until `code upgrade`.
    let second = world.publish("2.0.0", "greet-2.so");
    world.list("2.0.0", &second);
    let (ok, said) = world.code(&["install"]);
    assert!(ok && world.lock()["version"] == "1.0.0", "{said}");
    assert_eq!(world.lock()["community"], true);
    let (ok, said) = world.code(&["upgrade"]);
    assert!(ok && world.lock()["version"] == "2.0.0", "{said}");

    let (ok, said) = world.code(&["install", "nobodys"]);
    assert!(!ok && said.contains("unknown module 'nobodys'"), "{said}");
}

#[test]
fn a_manifest_changed_since_it_was_listed_is_refused() {
    let world = World::new("changed");
    let url = world.publish("1.0.0", "greet-1.so");
    world.list("1.0.0", &url);
    world.publish("1.0.0", "greet-other.so");
    let (ok, said) = world.code(&["install", "greet"]);
    assert!(!ok && said.contains("no longer the manifest"), "{said}");
    assert!(!world.0.join("project/.code/lock.json").exists());
}

#[test]
fn a_manifest_or_a_lock_that_names_a_path_is_refused() {
    let world = World::new("path");
    let url = world.publish("1.0.0", "../../../../escaped");
    let (ok, said) = world.code(&["install", &url]);
    assert!(!ok && said.contains("cannot be a module's asset"), "{said}");

    let kept = world.0.join("kept");
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        world.0.join("project/.code/lock.json"),
        r#"{"modules": {"greet": {"name": "greet", "version": "../../../../kept",
            "source": "x", "asset": "greet.so", "sha256": ""}}}"#,
    )
    .unwrap();
    let (ok, said) = world.code(&["uninstall", "greet"]);
    assert!(
        !ok && said.contains("cannot be a module's version"),
        "{said}"
    );
    assert!(kept.is_dir());
}
