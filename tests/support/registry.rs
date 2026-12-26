// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! A release on disk: a directory laid out as `releases/download/v<version>/`,
//! which `code install` reads through `CODE_MODULE_RELEASE` and `file://`.
//!
//! Pulled in beside `support/modules.rs`, which it builds the modules with.

use crate::modules;
use std::{fs, path::Path};

pub const VERSION: &str = "9.9.9";

/// This machine's module platform, as the assets are named.
pub fn platform() -> &'static str {
    code::module_install::current_platform()
}

/// What `CODE_MODULE_RELEASE` is for the release in `registry`.
pub fn release(registry: &Path) -> String {
    format!("file://{}/releases/tag/v{VERSION}", registry.display())
}

/// `name`'s `.so`, `.a` and JSON, as `publish-modules.yml` lays them out.
pub fn publish(registry: &Path, name: &str) {
    let dir = registry.join(format!("releases/download/v{VERSION}"));
    fs::create_dir_all(&dir).unwrap();
    for script in ["build-module.sh", "build-module-static.sh"] {
        let out = modules::script(script)
            .arg(name)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{script} {name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let platform = platform();
    let so = format!("{name}-{platform}.so");
    let archive = format!("{name}-{platform}.a");
    let libs = fs::read_to_string(dir.join(format!("{archive}.libs"))).unwrap();
    let sha256 = |asset: &str| code::module_install::sha256_of(&dir.join(asset)).unwrap();
    let contract =
        fs::read_to_string(modules::repo().join(format!("crates/modules/{name}/contract.json")))
            .unwrap();
    let contract: serde_json::Value = serde_json::from_str(&contract).unwrap();
    let manifest = serde_json::json!({
        "name": name,
        "version": VERSION,
        "abi_version": 2,
        "handlers": [],
        "capabilities": contract,
        "platforms": {
            platform: { "asset": so, "sha256": sha256(&so) },
            format!("{platform}-static"): {
                "asset": archive,
                "sha256": sha256(&archive),
                "link": libs.lines().collect::<Vec<_>>(),
            },
        },
    });
    fs::write(dir.join(format!("{name}.json")), manifest.to_string()).unwrap();
}
