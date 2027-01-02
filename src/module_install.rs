// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Module installation: the manifest, the lockfile, and the
//! download-and-verify flow behind `code install` / `remove` / `ls`.
//!
//! Everything here except [`fetch_url`] and [`download_to`] is plain
//! filesystem work over JSON, which keeps it unit-testable without a network
//! or a release to fetch. The layout managed is:
//!
//! ```text
//! <project>/.code/modules/<name>/<version>/   # installed bytes
//! <project>/.code/lock.json                   # what pins them
//! ~/.code/modules/<name>/<version>/           # global installs
//! ```
//!
//! Verification is two-sided: the sha256 is checked right after download,
//! and re-checked at load time while a lock entry exists (see `loader.rs`'s
//! fallback chain) — a tampered or replaced `.so` fails loudly instead of
//! loading. Artifact signing is a later phase, not day one.
//!
//! Gated behind the `install` feature: the wasm host has no filesystem story
//! at all (`NoModules`) and should not pay for serde in the bundle.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::introspection::{FieldDescription, HandlerDescription};

pub const LOCK_FILE_NAME: &str = "lock.json";

/// The directory installed modules live in under a `.code` directory —
/// defined in `loader.rs` because the resolver's fallback chain needs it
/// even when the installer isn't compiled in.
const MODULES_DIR_NAME: &str = crate::loader::MODULES_DIR;

/// One platform's asset inside a module manifest.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct PlatformAsset {
    /// Asset filename within the release, e.g. `console-linux-x86_64.so`.
    pub asset: String,
    /// Lowercase hex sha256 of that asset.
    pub sha256: String,
    /// For a native archive (`<platform>-static`): the system
    /// libraries a program linking it needs, as linker flags.
    #[serde(default)]
    pub link: Vec<String>,
}

/// Versioned, opt-in capability metadata carried by a module manifest.
///
/// A native module is not inspected or inferred here: what is absent is
/// unknown, not "no effect" or a guessed contract. A program that links a
/// module without `handler_contracts` is refused; the rest is optional.
/// `setup` remains the shorthand for the configuration handler and is surfaced
/// alongside this object.
///
/// 2: each handler says every class it answers (`answers`). Before Code 3 it
/// said one class with fields, or several without.
pub const CAPABILITIES_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModuleCapabilities {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<ConfigurationMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeouts: Option<BTreeMap<String, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler_contracts: Option<Vec<HandlerDescription>>,
    /// The module takes classes beyond its contracts, whatever they are
    /// called: one that carries particles somewhere else. What it does not
    /// know the name of is then no mistake.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_classes: bool,
    /// The classes it says to its base with `emit … to base`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emits: Vec<String>,
    /// Of a module written in Code: its links that something may be used for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<crate::introspection::LinkDescription>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConfigurationMetadata {
    pub handler: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<FieldDescription>>,
}

impl ModuleCapabilities {
    /// Whether this compiler reads it, and it says all it has to.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != CAPABILITIES_SCHEMA_VERSION {
            return Err(format!(
                "unsupported module capability metadata schema {} (supported: {}): it was \
                 written for another version of Code",
                self.schema_version, CAPABILITIES_SCHEMA_VERSION
            ));
        }
        for handler in self.handler_contracts.iter().flatten() {
            if handler.answers.is_empty() && !handler.other_answers {
                return Err(format!(
                    "the contract of '{}' does not say what it answers",
                    handler.name
                ));
            }
        }
        if self
            .effects
            .as_ref()
            .is_some_and(|effects| effects.iter().any(|effect| effect.is_empty()))
        {
            return Err("module capability metadata contains an empty effect".to_string());
        }
        if self
            .configuration
            .as_ref()
            .is_some_and(|configuration| configuration.handler.is_empty())
        {
            return Err(
                "module capability metadata has an empty configuration handler".to_string(),
            );
        }
        if self
            .timeouts
            .as_ref()
            .is_some_and(|timeouts| timeouts.keys().any(String::is_empty))
        {
            return Err("module capability metadata contains an empty timeout handler".to_string());
        }
        if self
            .handler_contracts
            .as_ref()
            .is_some_and(|contracts| contracts.iter().any(|contract| contract.name.is_empty()))
        {
            return Err(
                "module capability metadata contains an unnamed handler contract".to_string(),
            );
        }
        Ok(())
    }
}

/// A published module's `module.json` — what CI writes next to each release's
/// assets (see `.github/workflows/publish-modules.yml`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Manifest {
    pub name: String,
    /// SemVer without a leading `v` — the tag carries the `v`, the manifest
    /// does not.
    pub version: String,
    pub abi_version: u32,
    #[serde(default)]
    pub handlers: Vec<String>,
    #[serde(default)]
    pub vars: Vec<String>,
    /// The handler a stateful module must be sent before its others will
    /// work — `"Config"` for `fs`/`jwt`/…, `"Listen"` for `http_server`.
    /// Absent for a stateless module (`strings`, `crypto`, `json`, …). A
    /// tool that builds on `code` reads this to know what to emit for a manifest's
    /// config block; `code` itself does not act on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// Explicit module capability metadata. Older manifests omit this field;
    /// consumers must treat every omitted capability as unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModuleCapabilities>,
    /// Keyed by platform triple, e.g. `linux-x86_64`.
    pub platforms: BTreeMap<String, PlatformAsset>,
}

impl Manifest {
    fn parse(text: &str) -> Result<Self, String> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|e| format!("malformed module manifest: {e}"))?;
        if let Some(capabilities) = &manifest.capabilities {
            capabilities
                .validate()
                .map_err(|e| format!("malformed module manifest: {e}"))?;
        }
        let assets = manifest.platforms.values().map(|p| ("asset", &p.asset));
        for (what, text) in [("name", &manifest.name), ("version", &manifest.version)]
            .into_iter()
            .chain(assets)
        {
            plain(what, text).map_err(|e| format!("malformed module manifest: {e}"))?;
        }
        Ok(manifest)
    }

    /// The manifest at `path`.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("cannot read module manifest '{}': {e}", path.display()))?;
        Self::parse(&text)
    }

    /// The metadata a linked native module can expose to the handler catalog.
    pub fn native_metadata(&self) -> NativeModuleMetadata {
        NativeModuleMetadata {
            name: self.name.clone(),
            handlers: self.handlers.clone(),
            setup: self.setup.clone(),
            capabilities: self.capabilities.clone(),
        }
    }

    /// The asset for `platform`, if the manifest covers it.
    pub fn platform(&self, platform: &str) -> Option<&PlatformAsset> {
        self.platforms.get(platform)
    }
}

/// A name, version or asset becomes a file or directory of its own under an
/// install root, and a manifest or a lockfile is somebody else's text: one
/// that says `../..` would have bytes written, or deleted, anywhere.
fn plain(what: &str, text: &str) -> Result<(), String> {
    let kept = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+');
    if text.is_empty() || text.starts_with('.') || !text.chars().all(kept) {
        return Err(format!(
            "'{text}' cannot be a module's {what}: letters, digits and . _ - + only, and no \
             leading dot"
        ));
    }
    Ok(())
}

/// Metadata found for one linked native module. A missing manifest is
/// represented by the absence of this value; a manifest with missing optional
/// fields still returns a value with those fields unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeModuleMetadata {
    pub name: String,
    pub handlers: Vec<String>,
    pub setup: Option<String>,
    pub capabilities: Option<ModuleCapabilities>,
}

impl NativeModuleMetadata {
    /// What `code check` holds emits to this module to, as far as its
    /// manifest says. `handlers` alone is not enough: the names in manifests written
    /// before contracts were kept by hand, and some leave handlers out.
    pub fn contract(&self) -> crate::diagnostics::ModuleContract {
        let known = self.capabilities.as_ref();
        let trouble = known.and_then(|known| known.validate().err());
        let capabilities = known.filter(|_| trouble.is_none());
        crate::diagnostics::ModuleContract {
            trouble,
            name: self.name.clone(),
            handlers: capabilities.and_then(|known| known.handler_contracts.clone()),
            other_classes: capabilities.is_some_and(|known| known.other_classes),
            emits: capabilities.map_or_else(Vec::new, |known| known.emits.clone()),
            links: capabilities.and_then(|known| known.links.clone()),
        }
    }
}

/// Find explicit metadata for a resolved native module.
///
/// Vendored modules may put `<module>.json` beside the library. Installed
/// modules are read from the lockfile of the project that holds them, where
/// installation copied the manifest metadata: the entry's, or, for a file
/// linked from another project, that one's. No metadata is inferred from a
/// library's symbols or handler implementation.
pub fn native_metadata_for(
    entry: &Path,
    native_path: &Path,
) -> Result<Option<NativeModuleMetadata>, String> {
    let sidecar = native_path.with_extension("json");
    if sidecar.is_file() {
        return Ok(Some(Manifest::read(&sidecar)?.native_metadata()));
    }

    // Whole, since `main.code` alone names no folder to look upwards from.
    let own = std::path::absolute(entry)
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .and_then(crate::loader::find_project_code_dir);
    // `<its .code>/modules/<name>/<version>/<file>`
    let holder = native_path
        .ancestors()
        .nth(4)
        .filter(|dir| dir.ends_with(".code") && Some(*dir) != own.as_deref())
        .map(Path::to_path_buf);
    for code_dir in own.into_iter().chain(holder) {
        if let Some(found) = metadata_in(&code_dir, native_path)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// What the lockfile of `code_dir` has of the module at `native_path`.
fn metadata_in(
    code_dir: &Path,
    native_path: &Path,
) -> Result<Option<NativeModuleMetadata>, String> {
    let lock_path = code_dir.join(LOCK_FILE_NAME);
    if !lock_path.is_file() {
        return Ok(None);
    }
    let lock = read_lockfile(&lock_path)?;
    let resolved = crate::paths::canonical(native_path).map_err(|e| {
        format!(
            "cannot resolve native module '{}': {e}",
            native_path.display()
        )
    })?;
    let roots = [
        code_dir.join(MODULES_DIR_NAME),
        global_code_dir()
            .map(|global| global.join(MODULES_DIR_NAME))
            .unwrap_or_default(),
    ];
    for entry in lock.modules.values() {
        // Either file it was installed as: a program is read with the native
        // archive when there is one, and run with the shared library.
        let archive = entry.static_archive.as_ref().map(|archive| &archive.asset);
        let files = || std::iter::once(&entry.asset).chain(archive);
        for root in roots.iter().filter(|root| !root.as_os_str().is_empty()) {
            let installed = root.join(&entry.name).join(&entry.version);
            if files().any(|file| {
                crate::paths::canonical(installed.join(file)).ok().as_ref() == Some(&resolved)
            }) {
                return Ok(Some(NativeModuleMetadata {
                    name: entry.name.clone(),
                    handlers: entry.handlers.clone(),
                    setup: entry.setup.clone(),
                    capabilities: entry.capabilities.clone(),
                }));
            }
        }
    }
    Ok(None)
}

/// What the module a file links as `module_ref` says of itself, if it is
/// there and says anything.
pub fn linked_contract(
    from: &Path,
    module_ref: &str,
) -> Option<crate::diagnostics::ModuleContract> {
    let base = from.parent().unwrap_or(Path::new("."));
    let file = crate::loader::FilesystemResolver::native_file(base, module_ref)?;
    let metadata = native_metadata_for(from, &file).ok()??;
    Some(metadata.contract())
}

/// Where the modules published from this repository live, at this repository's version.
///
/// A compiled-in list rather than an index fetched over the network:
/// one `v*` tag releases the CLI and every module together, so a
/// name plus this binary's own version already *is* the address, and there is
/// no "latest version" left for an index to answer. It also means a wrong
/// name is answered locally and `code list` needs no network at all.
/// `tests/first_party_modules.rs` holds this list to `crates/modules/` and to
/// the publish workflow's matrix, so a module cannot be added to one and
/// forgotten in the others — which is exactly how the index it replaces came
/// to be missing two.
pub const FIRST_PARTY: &[&str] = &[
    "arrays",
    "azure_blob",
    "blob_fs",
    "blob_storage",
    "blob_storage_mock",
    "canvas",
    "cloud_drive",
    "cloud_drive_mock",
    "crypto",
    "env",
    "fs",
    "git",
    "git_mock",
    "http_client",
    "http_server",
    "interpreter",
    "json",
    "json_store",
    "vacuole",
    "jwt",
    "localai",
    "localai_mock",
    "azure_mailer",
    "mailer",
    "mailer_mock",
    "markdown",
    "math",
    "indexeddb",
    "media",
    "membrane",
    "mongodb",
    "mongodb_mock",
    "net_client",
    "net_server",
    "objects",
    "oauth",
    "oauth_mock",
    "process",
    "random",
    "strings",
    "clipboard",
    "telemetry",
    "console",
    "dom",
    "guest",
    "router",
    "searchxng",
    "api_registry",
    "storage",
    "time",
    "timer",
    "mqtt",
    "ntfy",
    "tty",
    "syntax",
    "pty",
    "window",
    "uuid",
    "xml",
    "regex",
    "csv",
];

/// Where this repository's releases live. Overridable for offline work and
/// pre-deploy dogfooding: point `CODE_MODULE_RELEASE` at any release tag page
/// serving the same assets.
const RELEASES_TAG_URL: &str = "https://github.com/codelovesme/code/releases/tag";

/// The release page a first-party module of `version` comes from.
pub fn first_party_source(version: &str) -> String {
    std::env::var("CODE_MODULE_RELEASE")
        .unwrap_or_else(|_| format!("{RELEASES_TAG_URL}/v{version}"))
}

/// The modules other people publish that install by name:
/// `community/modules.json`, as `main` has it, so a name works from the day it
/// is merged. `CODE_COMMUNITY_INDEX` names another.
const COMMUNITY_INDEX_URL: &str =
    "https://raw.githubusercontent.com/codelovesme/code/main/community/modules.json";

/// What installing needs of the index. The rest of an entry is for the site.
#[derive(serde::Deserialize)]
struct CommunityIndex {
    modules: BTreeMap<String, CommunityModule>,
}

#[derive(serde::Deserialize)]
struct CommunityModule {
    /// The URL of the manifest, at the author's own release.
    manifest: String,
    /// The hash of that manifest, which names the hash of every asset: the
    /// bytes are the reviewed ones, or nothing is installed.
    sha256: String,
}

/// One pinned module in `.code/lock.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LockEntry {
    pub name: String,
    pub version: String,
    /// Where the bytes came from — the release URL for index installs, the
    /// full URL given verbatim for community installs. Provenance, not
    /// authority: verification is the hash.
    pub source: String,
    /// The asset filename the bytes were downloaded as.
    pub asset: String,
    /// Lowercase hex sha256 of the installed bytes. Re-checked at load time.
    pub sha256: String,
    /// Handler names copied from the manifest. Names are explicit discovery
    /// data; a contract is still absent unless `capabilities.handler_contracts`
    /// declares one.
    #[serde(default)]
    pub handlers: Vec<String>,
    /// The module's setup handler, copied from its `module.json` — the
    /// particle a stateful module needs before its others work. `None` for a
    /// stateless module. Recorded so a tool that builds on `code` has it locally
    /// without re-fetching the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// Capability metadata copied from the manifest so introspection works
    /// offline and remains tied to the bytes pinned by this entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModuleCapabilities>,
    /// `true` when the module lives in `~/.code/modules/` rather than the
    /// project-local directory.
    #[serde(default)]
    pub global: bool,
    /// `true` when the name was found in the community index, which is then
    /// where `code upgrade` looks for a newer version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub community: bool,
    /// The same version's native archive, when its release carries one
    /// (`<platform>-static`): what a native build links the
    /// module into the program from. Absent in a lock written before, or
    /// for a release without one — a static link of it is then an error
    /// that says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub static_archive: Option<StaticArchive>,
}

/// A native archive pinned beside a module's `.so`, installed
/// in the same `<name>/<version>/` directory with `<asset>.libs` next to it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StaticArchive {
    pub asset: String,
    /// Lowercase hex sha256, re-checked at load time like the `.so`'s.
    pub sha256: String,
    /// System libraries the final link needs, as linker flags.
    #[serde(default)]
    pub link: Vec<String>,
}

/// The project's `.code/lock.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lockfile {
    #[serde(default)]
    pub modules: BTreeMap<String, LockEntry>,
}

impl Lockfile {
    fn parse(text: &str) -> Result<Self, String> {
        let lock: Self =
            serde_json::from_str(text).map_err(|e| format!("malformed lockfile: {e}"))?;
        for entry in lock.modules.values() {
            let archive = entry.static_archive.as_ref().map(|a| ("asset", &a.asset));
            for (what, text) in [
                ("name", &entry.name),
                ("version", &entry.version),
                ("asset", &entry.asset),
            ]
            .into_iter()
            .chain(archive)
            {
                plain(what, text).map_err(|e| format!("malformed lockfile: {e}"))?;
            }
        }
        Ok(lock)
    }

    fn render(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }
}

/// Where a module's bytes live for a given script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallScope {
    /// `<nearest .code dir>/modules/...` — the default.
    Project,
    /// `~/.code/modules/...` — `code install --global`.
    Global,
}

/// The host triple our artifacts are keyed by, e.g. `linux-x86_64`.
///
/// Read from the process environment once per call — cheap, and the only
/// place in this module that touches the host at all. Tests pin expectations
/// against whatever machine runs them, which is exactly the contract: the
/// manifest must cover *this* machine.
pub fn current_platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "macos-x86_64",
        ("macos", "aarch64") => "macos-arm64",
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-arm64",
        other => panic!("unsupported host for module installs: {other:?}"),
    }
}

/// The project `.code` directory for `cwd`, creating `<cwd>/.code` when no
/// ancestor has one — installing somewhere must always have somewhere to go,
/// exactly as `npm install` creates `node_modules/` on demand.
pub fn ensure_project_code_dir(cwd: &Path) -> Result<PathBuf, String> {
    // The walk-up lives in `loader.rs` (always compiled): one definition of
    // "what counts as this project" for both the resolver and the installer.
    if let Some(dir) = crate::loader::find_project_code_dir(cwd) {
        return Ok(dir);
    }
    let dir = cwd.join(".code");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
    Ok(dir)
}

/// The user-global `.code` directory (`~/.code`).
pub fn global_code_dir() -> Option<PathBuf> {
    crate::paths::home().map(|h| h.join(".code"))
}

/// The modules root for `scope` relative to `cwd`: either the nearest
/// project `.code/modules` or `~/.code/modules`.
pub fn modules_root(cwd: &Path, scope: InstallScope) -> Option<PathBuf> {
    match scope {
        InstallScope::Project => {
            crate::loader::find_project_code_dir(cwd).map(|c| c.join(MODULES_DIR_NAME))
        }
        InstallScope::Global => global_code_dir().map(|g| g.join(MODULES_DIR_NAME)),
    }
}

/// The lockfile path for `cwd`: the nearest project `.code/lock.json`. There
/// is deliberately no global lockfile — a global install is recorded in the
/// lockfile of whichever project installs it, flagged `"global": true`.
pub fn lockfile_path(cwd: &Path) -> Option<PathBuf> {
    crate::loader::find_project_code_dir(cwd).map(|c| c.join(LOCK_FILE_NAME))
}

/// Load the lockfile at `path`, treating a missing file as an empty one.
pub fn read_lockfile(path: &Path) -> Result<Lockfile, String> {
    match fs::read_to_string(path) {
        Ok(text) => Lockfile::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Lockfile::default()),
        Err(e) => Err(format!("cannot read '{}': {e}", path.display())),
    }
}

/// Write the lockfile via a sibling temp file plus rename, so a crash
/// mid-write cannot leave a truncated one behind.
pub fn write_lockfile(path: &Path, lock: &Lockfile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create '{}': {e}", parent.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, lock.render())
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|e| format!("cannot write '{}': {e}", path.display()))
}

/// The installed location of `name@version` under `root`, creating the
/// directories on the way down.
pub fn install_dir(root: &Path, name: &str, version: &str) -> Result<PathBuf, String> {
    let dir = root.join(name).join(version);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
    Ok(dir)
}

/// Fetch `url` with curl, separating "the server answered, with this status"
/// from "the fetch itself failed" — which is what lets a 404 be reported as a
/// missing thing rather than as a broken network.
///
/// curl rather than a Rust HTTP stack: the binary already shells out to the
/// system toolchain (`cc`, `nm`), and a static TLS dependency would bloat
/// every build of `code` for one subcommand. `-w` appends the final status
/// after the body, on its own line, which is why the split is from the end;
/// `-S` (rather than the `-f` this used to carry) keeps curl's stderr for a
/// real transport failure, which is usually enough to act on.
pub fn fetch_url_status(url: &str) -> Result<(u32, String), String> {
    let output = std::process::Command::new("curl")
        .args(["-sSL", "--max-time", "60", "-w", "\n%{http_code}", url])
        .output()
        .map_err(|e| format!("failed to run curl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "failed to fetch '{url}': {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let (body, status) = text
        .rsplit_once('\n')
        .ok_or_else(|| format!("curl reported no status for '{url}'"))?;
    let status = status
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("curl reported no status for '{url}'"))?;
    // A `file://` registry — a release laid out on disk, for trying modules
    // before publishing them — has no HTTP status: curl says
    // 0 for a read that worked, and fails outright for one that did not.
    let status = if status == 0 && url.starts_with("file://") {
        200
    } else {
        status
    };
    Ok((status, body.to_string()))
}

/// Fetch `url`, treating any non-2xx answer as a failure. Callers that need
/// to tell a 404 apart use [`fetch_url_status`] directly.
pub fn fetch_url(url: &str) -> Result<String, String> {
    match fetch_url_status(url)? {
        (status, body) if (200..300).contains(&status) => Ok(body),
        (status, _) => Err(format!("failed to fetch '{url}': HTTP {status}")),
    }
}

/// Download `url` straight to `dest` (streaming, no full-body allocation).
pub fn download_to(url: &str, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create '{}': {e}", parent.display()))?;
    }
    let status = std::process::Command::new("curl")
        .args(["-fSL", "--max-time", "300", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .map_err(|e| format!("failed to run curl: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(dest);
        return Err(format!(
            "failed to download '{url}' to '{}'",
            dest.display()
        ));
    }
    Ok(())
}

/// Lowercase hex sha256 of a file, via `sha256sum` (coreutils — same
/// toolchain assumption as `cc`/`nm`), or `shasum -a 256` where there is no
/// coreutils (macOS ships Perl's `shasum`). Both print `<hash>  <path>`.
/// Windows has `certutil` on every machine and seldom either of those.
#[cfg(not(windows))]
pub fn sha256_of(path: &Path) -> Result<String, String> {
    let output = std::process::Command::new("sha256sum")
        .arg(path)
        .output()
        .or_else(|_| {
            std::process::Command::new("shasum")
                .args(["-a", "256"])
                .arg(path)
                .output()
        })
        .map_err(|e| format!("failed to run sha256sum or shasum: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "sha256sum failed on '{}': {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .next()
        .map(str::to_lowercase)
        .ok_or_else(|| format!("unexpected sha256sum output for '{}'", path.display()))
}

/// As above, with `certutil -hashfile`, which prints a heading line, the
/// hash (spaced into pairs on older Windows), and a closing line.
#[cfg(windows)]
pub fn sha256_of(path: &Path) -> Result<String, String> {
    let output = std::process::Command::new("certutil")
        .arg("-hashfile")
        .arg(path)
        .arg("SHA256")
        .output()
        .map_err(|e| format!("failed to run certutil: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "certutil failed on '{}': {}",
            path.display(),
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.replace(' ', "").to_lowercase())
        .find(|line| line.len() == 64 && line.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| format!("unexpected certutil output for '{}'", path.display()))
}

/// Verify `path`'s contents against `expected` (hex, case-insensitive).
pub fn verify_sha256(path: &Path, expected: &str) -> Result<bool, String> {
    let actual = sha256_of(path)?;
    Ok(actual.eq_ignore_ascii_case(expected.trim()))
}

/// Split a GitHub Releases tag URL into the base its downloadable assets
/// live under: `…/releases/tag/v1.0.0` → `…/releases/download/v1.0.0`.
pub fn release_asset_base(release_url: &str) -> Result<String, String> {
    let trimmed = release_url.trim_end_matches('/');
    let idx = trimmed.find("/releases/tag/").ok_or_else(|| {
        format!("'{release_url}' is not a GitHub Releases tag URL (expected …/releases/tag/TAG)")
    })?;
    Ok(format!(
        "{}/releases/download/{}",
        &trimmed[..idx],
        &trimmed[idx + "/releases/tag/".len()..]
    ))
}

/// The manifest URL for a source URL: a first-party module's source is its
/// release *tag page*, which serves HTML — the manifest is an asset, so the
/// URL has to cross over to `/releases/download/` first (`release_asset_base`)
/// before `{name}.json` is appended. Any other URL is taken to be the
/// manifest itself, which is how a community module installs.
///
/// Appending to the tag page directly does not work: GitHub answers
/// `…/releases/tag/TAG/console.json` with **200 and an HTML page** rather
/// than a 404, so the failure surfaces as `malformed module manifest:
/// expected value at line 8 column 1` — the eighth line of GitHub's markup.
pub fn manifest_url_for(source: &str, name: &str) -> String {
    match release_asset_base(source) {
        Ok(base) => format!("{base}/{name}.json"),
        // Not a tag page, so it is the manifest.
        Err(_) => source.to_string(),
    }
}

/// Where a reference leads: the manifest, and what the lock says of it.
struct Resolved {
    manifest: Manifest,
    source: String,
    community: bool,
}

/// Resolve an install reference by fetching its manifest.
///
/// - `https://…` → a module by URL, which must point at the manifest itself (a
///   release page would serve HTML, not JSON).
/// - a first-party name → no lookup: one tag releases the CLI and every module
///   together, so `cli_version` names the release the module comes from.
/// - any other name → the community index.
fn resolve_reference(reference: &str, cli_version: &str) -> Result<Resolved, String> {
    if ["http://", "https://", "file://"]
        .iter()
        .any(|scheme| reference.starts_with(scheme))
    {
        return Ok(Resolved {
            manifest: Manifest::parse(&fetch_url(reference)?)?,
            source: reference.to_string(),
            community: false,
        });
    }
    if !FIRST_PARTY.contains(&reference) {
        return community_module(reference);
    }
    let source = first_party_source(cli_version);
    let url = manifest_url_for(&source, reference);
    let (status, body) = fetch_url_status(&url)?;
    if status == 404 {
        return Err(format!(
            "'{reference}' is a first-party module, but the release at {source} does not carry \
             it — a `code` built from source may be newer than its last release"
        ));
    }
    if !(200..300).contains(&status) {
        return Err(format!("failed to fetch '{url}': HTTP {status}"));
    }
    Ok(Resolved {
        manifest: named(Manifest::parse(&body)?, reference, &url)?,
        source,
        community: false,
    })
}

/// `manifest`, if it is `name`'s.
fn named(manifest: Manifest, name: &str, url: &str) -> Result<Manifest, String> {
    if manifest.name != name {
        return Err(format!(
            "{url} says it is '{}', not '{name}' — refusing to install",
            manifest.name
        ));
    }
    Ok(manifest)
}

/// `name` in the community index, whose manifest is the reviewed one.
fn community_module(name: &str) -> Result<Resolved, String> {
    let index_url =
        std::env::var("CODE_COMMUNITY_INDEX").unwrap_or_else(|_| COMMUNITY_INDEX_URL.to_string());
    let index = fetch_url(&index_url)
        .map_err(|e| format!("'{name}' is not a first-party module, and {e}"))?;
    let index: CommunityIndex = serde_json::from_str(&index)
        .map_err(|e| format!("malformed community index at {index_url}: {e}"))?;
    let Some(entry) = index.modules.get(name) else {
        return Err(format!(
            "unknown module '{name}': it is neither first-party (`code list` names those) nor in \
             the community index. A module of anyone's installs by the URL of its manifest"
        ));
    };

    // Hashed as the file it is, in a directory nobody else has put there.
    let dir = std::env::temp_dir().join(format!(
        "code-manifest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    fs::create_dir(&dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
    let file = dir.join("manifest.json");
    let manifest = fetch_url(&entry.manifest).and_then(|text| {
        fs::write(&file, &text).map_err(|e| format!("cannot write '{}': {e}", file.display()))?;
        if !verify_sha256(&file, &entry.sha256)? {
            return Err(format!(
                "{} is no longer the manifest the community index was reviewed with — refusing \
                 to install '{name}'",
                entry.manifest
            ));
        }
        named(Manifest::parse(&text)?, name, &entry.manifest)
    });
    let _ = fs::remove_dir_all(&dir);
    Ok(Resolved {
        manifest: manifest?,
        source: entry.manifest.clone(),
        community: true,
    })
}

/// The outcome of an install, for the CLI to report.
pub struct InstalledModule {
    pub name: String,
    pub version: String,
    /// Where the bytes landed.
    pub path: PathBuf,
    pub sha256: String,
    pub global: bool,
    /// Where a community module's manifest is, when the index led there.
    pub community: Option<String>,
}

/// Install `reference` (a name or full URL) into `scope`, from
/// `cwd`. Downloads the asset for `platform` — the machine's own when `None`
/// — verifies its sha256 against the manifest, lays it down under
/// `<root>/<name>/<version>/`, and records a lock entry. An existing
/// identical install is left alone; a different one is replaced.
///
/// `platform` is asked for rather than assumed because a browser application
/// does not run on the machine that builds it: `wasm32` is a real target with
/// no host to detect it from, and installing the machine's `.so` for a page
/// would be installing something that cannot be opened there.
pub fn install(
    cwd: &Path,
    reference: &str,
    scope: InstallScope,
    cli_version: &str,
    platform: Option<&str>,
) -> Result<InstalledModule, String> {
    install_as(cwd, reference, scope, cli_version, platform, None)
}

/// [`install`], and with `pinned`, only the bytes that lock entry names.
fn install_as(
    cwd: &Path,
    reference: &str,
    scope: InstallScope,
    cli_version: &str,
    platform: Option<&str>,
    pinned: Option<&LockEntry>,
) -> Result<InstalledModule, String> {
    let Resolved {
        manifest,
        source,
        community,
    } = resolve_reference(reference, cli_version)?;
    // One the lock already has from the index is fetched by its URL.
    let community = community || pinned.is_some_and(|entry| entry.community);
    let (name, version) = (manifest.name.clone(), manifest.version.clone());

    // Nearest project wins; a bare directory becomes a project on demand.
    let code_dir = ensure_project_code_dir(cwd)?;
    let root = match scope {
        InstallScope::Project => code_dir.join(MODULES_DIR_NAME),
        InstallScope::Global => global_code_dir()
            .map(|g| g.join(MODULES_DIR_NAME))
            .ok_or_else(|| "cannot locate ~/.code to install into (no HOME?)".to_string())?,
    };

    let manifest_url = manifest_url_for(&source, &name);
    let platform = match platform {
        Some(platform) => platform,
        None => current_platform(),
    };
    let asset = manifest.platform(platform).ok_or_else(|| {
        let mut offered: Vec<&str> = manifest.platforms.keys().map(|k| k.as_str()).collect();
        offered.sort_unstable();
        format!(
            "module '{name}' has no artifact for {platform} — this release offers {}",
            match offered.as_slice() {
                [] => "none at all".to_string(),
                names => names.join(", "),
            }
        )
    })?;

    if let Some(entry) = pinned {
        // Another machine's lock names another platform's asset, whose bytes
        // say nothing about this one's.
        if asset.asset == entry.asset && !asset.sha256.eq_ignore_ascii_case(&entry.sha256) {
            return Err(format!(
                "{source} no longer has the bytes the lock names (sha256 {}) — `code upgrade` \
                 takes the module from this release",
                entry.sha256
            ));
        }
    }

    let dir = install_dir(&root, &name, &version)?;
    let dest = dir.join(asset.asset.clone());

    // Replace any previous bytes for this name+version before downloading,
    // so a failed download never leaves stale-but-pinned files behind.
    let _ = fs::remove_file(&dest);
    let asset_url = if source.contains("/releases/tag/") {
        let base = release_asset_base(&source)?;
        format!("{base}/{}", asset.asset)
    } else {
        // Direct-URL source: the manifest was fetched from there, so the
        // assets sit alongside it — swap the trailing manifest name for the
        // asset name.
        let stem = manifest_url.trim_end_matches(&format!("/{name}.json"));
        format!("{stem}/{}", asset.asset)
    };
    download_to(&asset_url, &dest)?;

    if !verify_sha256(&dest, &asset.sha256)? {
        let _ = fs::remove_file(&dest);
        return Err(format!(
            "sha256 mismatch for '{name}@{version}' — the downloaded bytes do not match the \
             manifest; refusing to install (partial file removed)"
        ));
    }

    // The same version's native archive, when the release carries one:
    // what a native build links the module into the program
    // from. Its link flags go beside it, as `<asset>.libs`, which is where
    // `code build` reads them. A release without one installs as before.
    let static_archive = match manifest.platform(&format!("{platform}-static")) {
        None => None,
        Some(archive) => {
            let archive_dest = dir.join(&archive.asset);
            let _ = fs::remove_file(&archive_dest);
            let url = format!(
                "{}/{}",
                asset_url.rsplit_once('/').map_or("", |(stem, _)| stem),
                archive.asset
            );
            download_to(&url, &archive_dest)?;
            if !verify_sha256(&archive_dest, &archive.sha256)? {
                let _ = fs::remove_file(&archive_dest);
                return Err(format!(
                    "sha256 mismatch for '{name}@{version}''s native archive — refusing to \
                     install it (partial file removed)"
                ));
            }
            let libs = archive_dest.with_file_name(format!("{}.libs", archive.asset));
            let text: String = archive
                .link
                .iter()
                .map(|flag| format!("{flag}\n"))
                .collect();
            fs::write(&libs, text)
                .map_err(|e| format!("cannot write '{}': {e}", libs.display()))?;
            Some(StaticArchive {
                asset: archive.asset.clone(),
                sha256: archive.sha256.clone(),
                link: archive.link.clone(),
            })
        }
    };

    // Record the lock entry in the project's .code dir. A global install
    // still lands in the *project's* lockfile, flagged — there is no global
    // lockfile by design.
    let lock_path = code_dir.join(LOCK_FILE_NAME);
    let mut lock = read_lockfile(&lock_path)?;
    lock.modules.insert(
        name.clone(),
        LockEntry {
            name: name.clone(),
            version: version.clone(),
            source: source.clone(),
            asset: asset.asset.clone(),
            sha256: asset.sha256.clone(),
            handlers: manifest.handlers.clone(),
            setup: manifest.setup.clone(),
            capabilities: manifest.capabilities.clone(),
            global: scope == InstallScope::Global,
            community,
            static_archive,
        },
    );
    write_lockfile(&lock_path, &lock)?;

    Ok(InstalledModule {
        name,
        version,
        path: dest,
        sha256: asset.sha256.clone(),
        global: scope == InstallScope::Global,
        community: community.then_some(source),
    })
}

/// A module of the lock, and how fetching it went.
pub type ByName = (String, Result<InstalledModule, String>);

/// Fetches every module the project's lock names: as the lock has them, or,
/// with `upgrade`, from this binary's own release (a community module from the
/// index, and one installed by URL again from its URL). One that cannot be fetched does not stop the others.
pub fn install_locked(cwd: &Path, upgrade: bool, cli_version: &str) -> Result<Vec<ByName>, String> {
    let lock_path = lockfile_path(cwd)
        .ok_or_else(|| "no project here: nothing has a .code/lock.json".to_string())?;
    let lock = read_lockfile(&lock_path)?;
    let mut done = Vec::new();
    for (name, entry) in &lock.modules {
        let first_party = FIRST_PARTY.contains(&name.as_str())
            && !entry.source.trim_end_matches('/').ends_with(".json");
        let by_name = first_party || (upgrade && entry.community);
        let reference = if by_name { name } else { &entry.source };
        let version = if upgrade { cli_version } else { &entry.version };
        let scope = if entry.global {
            InstallScope::Global
        } else {
            InstallScope::Project
        };
        // A page's module stays a page's; any other is this machine's.
        let platform = entry.asset.contains("-wasm32.").then_some("wasm32");
        let pinned = (!upgrade).then_some(entry);
        let result = install_as(cwd, reference, scope, version, platform, pinned);
        let result = result.map_err(|e| match e.contains("`code upgrade`") || upgrade {
            true => e,
            false => format!("{e} (`code upgrade` takes the module from this release)"),
        });
        done.push((name.clone(), result));
    }
    Ok(done)
}

/// Uninstall `name` from `cwd`'s lockfile and delete its installed bytes in
/// both scopes. Missing pieces are reported, not errors — uninstalling should
/// be idempotent.
pub fn uninstall(cwd: &Path, name: &str) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();

    let mut removed_entry = false;
    if let Some(lock_path) = lockfile_path(cwd) {
        let mut lock = read_lockfile(&lock_path)?;
        if let Some(entry) = lock.modules.remove(name) {
            removed_entry = true;
            for root in [
                modules_root(cwd, InstallScope::Project),
                modules_root(cwd, InstallScope::Global),
            ]
            .into_iter()
            .flatten()
            {
                let dir = root.join(&entry.name).join(&entry.version);
                match fs::remove_dir_all(&dir) {
                    Ok(()) => notes.push(format!("removed {}", dir.display())),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => notes.push(format!("left '{}' ({e})", dir.display())),
                }
            }
            write_lockfile(&lock_path, &lock)?;
        }
    }

    if !removed_entry {
        notes.push(format!(
            "'{name}' is not in the lockfile — nothing to remove"
        ));
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> &'static str {
        r#"{
          "name": "console",
          "version": "1.0.0",
          "abi_version": 1,
          "handlers": ["echo"],
          "vars": [],
          "platforms": {
            "linux-x86_64": {
              "asset": "console-linux-x86_64.so",
              "sha256": "abc123def456abc123def456abc123def456abc123def456abc123def456abc123"
            },
            "wasm32": {
              "asset": "console-wasm32.a",
              "sha256": "def456abc123def456abc123def456abc123def456abc123def456abc123def4"
            }
          }
        }"#
    }

    /// `wasm32` is a platform like any other in this table, and it is the one
    /// that cannot be detected: an application built for a browser does not
    /// run where it was built, so `code install --platform wasm32` asks for
    /// it by name. The archive extension is the visible difference — a page
    /// has no dlopen, so what it needs is linked in rather than opened.
    #[test]
    fn a_manifest_offers_the_browser_archive_alongside_the_machine_library() {
        let m = Manifest::parse(sample_manifest()).expect("sample manifest parses");
        let wasm = m.platform("wasm32").expect("wasm32 is offered");
        assert_eq!(wasm.asset, "console-wasm32.a");
        assert!(m.platform("wasm64").is_none(), "only what is listed");
    }

    #[test]
    fn manifest_parses_and_looks_up_platforms() {
        let m = Manifest::parse(sample_manifest()).expect("sample manifest parses");
        assert_eq!(m.name, "console");
        assert_eq!(m.version, "1.0.0");
        assert_eq!(m.abi_version, 1);
        assert_eq!(m.handlers, vec!["echo"]);
        // No `setup` key in the sample — a stateless module.
        assert_eq!(m.setup, None);
        let asset = m.platform(current_platform());
        if current_platform() == "linux-x86_64" {
            assert!(
                asset.is_some(),
                "this machine must be covered by the sample"
            );
            assert_eq!(asset.unwrap().asset, "console-linux-x86_64.so");
        } else {
            assert!(asset.is_none());
        }
        assert!(m.platform("no-such-platform").is_none());
    }

    #[test]
    fn manifest_rejects_garbage() {
        assert!(Manifest::parse("not json").is_err());
        assert!(
            Manifest::parse(r#"{"name":"x"}"#).is_err(),
            "missing fields must fail"
        );
    }

    #[test]
    fn manifest_carries_a_setup_handler_when_present() {
        let text = r#"{
          "name": "fs", "version": "1.0.0", "abi_version": 1,
          "handlers": ["Config", "ReadFile"], "vars": [], "setup": "Config",
          "platforms": { "linux-x86_64": { "asset": "fs-linux-x86_64.so", "sha256": "0" } }
        }"#;
        assert_eq!(
            Manifest::parse(text).unwrap().setup.as_deref(),
            Some("Config")
        );
    }

    #[test]
    fn manifest_preserves_explicit_capability_metadata() {
        let text = r#"{
          "name": "http", "version": "1.0.0", "abi_version": 1,
          "handlers": ["Config", "Get"], "vars": [], "setup": "Config",
          "capabilities": {
            "schema_version": 2,
            "effects": ["network"],
            "timeouts": {"Get": 1000},
            "handler_contracts": [
              {"name": "Get", "fields": [{"wire_name": "url", "type": "String"}], "answers": [{"name": "Response", "fields": []}]}
            ]
          },
          "platforms": {}
        }"#;
        let manifest = Manifest::parse(text).expect("capabilities parse");
        let capabilities = manifest.capabilities.expect("capabilities present");
        assert_eq!(capabilities.schema_version, 2);
        assert_eq!(
            capabilities.effects.as_deref(),
            Some(["network".to_string()].as_slice())
        );
        assert_eq!(capabilities.timeouts.as_ref().unwrap()["Get"], 1000);
        assert_eq!(
            capabilities.handler_contracts.as_ref().unwrap()[0].fields[0]
                .type_name
                .as_deref(),
            Some("String")
        );
    }

    #[test]
    fn manifest_rejects_an_unsupported_capability_schema() {
        let text = r#"{
          "name": "x", "version": "1.0.0", "abi_version": 1,
          "capabilities": {"schema_version": 1}, "platforms": {}
        }"#;
        let error = Manifest::parse(text).expect_err("unsupported schema must fail");
        assert!(error.contains("unsupported module capability metadata schema"));
        let silent = text.replace(
            "\"schema_version\": 1",
            "\"schema_version\": 2, \"handler_contracts\": [{\"name\": \"Go\", \"fields\": []}]",
        );
        let error = Manifest::parse(&silent).expect_err("a contract says what is answered");
        assert!(error.contains("'Go' does not say what it answers"));
    }

    #[test]
    fn lockfile_round_trips_a_setup_handler() {
        let mut lock = Lockfile::default();
        lock.modules.insert(
            "fs".to_string(),
            LockEntry {
                name: "fs".to_string(),
                version: "1.1.4".to_string(),
                source: "https://example.org/r".to_string(),
                asset: "fs-linux-x86_64.so".to_string(),
                sha256: "cd".repeat(32),
                handlers: vec!["Config".to_string()],
                setup: Some("Config".to_string()),
                capabilities: Some(ModuleCapabilities {
                    schema_version: CAPABILITIES_SCHEMA_VERSION,
                    effects: Some(vec!["filesystem".to_string()]),
                    configuration: None,
                    timeouts: Some(BTreeMap::from([("ReadFile".to_string(), 1000)])),
                    handler_contracts: None,
                    other_classes: false,
                    emits: Vec::new(),
                    links: None,
                }),
                global: false,
                community: false,
                static_archive: None,
            },
        );
        let back = Lockfile::parse(&lock.render()).unwrap();
        assert_eq!(back, lock);
        assert_eq!(
            back.modules["fs"].setup.as_deref(),
            Some("Config"),
            "the setup handler must survive a lockfile write/read"
        );
        assert_eq!(back.modules["fs"].handlers, vec!["Config"]);
        assert_eq!(
            back.modules["fs"].capabilities.as_ref().unwrap().effects,
            Some(vec!["filesystem".to_string()])
        );
    }

    #[test]
    fn lockfile_round_trips() {
        let mut lock = Lockfile::default();
        lock.modules.insert(
            "console".to_string(),
            LockEntry {
                name: "console".to_string(),
                version: "1.0.0".to_string(),
                source: "https://example.org/release".to_string(),
                asset: "console-linux-x86_64.so".to_string(),
                sha256: "ab".repeat(32),
                handlers: vec!["Print".to_string()],
                setup: None,
                capabilities: None,
                global: false,
                community: false,
                static_archive: None,
            },
        );
        let text = lock.render();
        let back = Lockfile::parse(&text).expect("rendered lockfile parses");
        assert_eq!(lock, back);
        // A missing `global` key reads as false — older lockfiles stay valid.
        let minimal =
            r#"{"modules":{"a":{"name":"a","version":"1","source":"s","asset":"f","sha256":"h"}}}"#;
        let parsed = Lockfile::parse(minimal).unwrap();
        assert!(!parsed.modules["a"].global);
    }

    /// An installed module can be two files, and a program is read with the
    /// archive when there is one: the lockfile's entry is found by either.
    #[test]
    fn installed_metadata_is_found_by_the_library_and_by_the_archive() {
        let tmp =
            std::env::temp_dir().join(format!("code-install-test-meta-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let installed = tmp.join(".code/modules/console/1.0.0");
        fs::create_dir_all(&installed).unwrap();
        for file in ["console.so", "console.a", "other.a"] {
            fs::write(installed.join(file), "x").unwrap();
        }
        fs::write(
            tmp.join(".code").join(LOCK_FILE_NAME),
            r#"{"modules": {"console": {
                "name": "console", "version": "1.0.0", "source": "here",
                "asset": "console.so", "sha256": "h", "handlers": ["Print"],
                "static_archive": {"asset": "console.a", "sha256": "h", "link": []}
            }}}"#,
        )
        .unwrap();
        // A program elsewhere links a file of this project, which has the module:
        // with a lockfile of its own, and with none.
        fs::create_dir_all(tmp.join("other/.code")).unwrap();
        fs::write(tmp.join("other/.code").join(LOCK_FILE_NAME), "{}").unwrap();
        for entry in ["main.code", "other/main.code", "../main.code"] {
            let found = |file: &str| {
                native_metadata_for(&tmp.join(entry), &installed.join(file))
                    .unwrap()
                    .map(|metadata| metadata.handlers)
            };
            let print = Some(vec!["Print".to_string()]);
            assert_eq!(found("console.so"), print, "{entry}");
            assert_eq!(found("console.a"), print, "{entry}");
            assert_eq!(found("other.a"), None, "{entry}");
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn release_asset_base_maps_tag_to_download() {
        let url = "https://github.com/o/r/releases/tag/modules/console/v1.0.0";
        assert_eq!(
            release_asset_base(url).unwrap(),
            "https://github.com/o/r/releases/download/modules/console/v1.0.0"
        );
        // Trailing slashes are tolerated.
        assert_eq!(
            release_asset_base(&format!("{url}/")).unwrap(),
            release_asset_base(url).unwrap()
        );
        assert!(release_asset_base("https://example.org/x.json").is_err());
    }

    #[test]
    fn manifest_url_for_distinguishes_pages_from_direct_urls() {
        // The manifest is an asset, so a tag page has to cross over to
        // `/releases/download/` — appending to the page itself gets HTML back
        // with a 200.
        let tag_page = "https://github.com/o/r/releases/tag/modules/console/v1.0.0";
        assert_eq!(
            manifest_url_for(tag_page, "console"),
            "https://github.com/o/r/releases/download/modules/console/v1.0.0/console.json"
        );
        // A download URL pointing straight at the manifest is itself the
        // manifest — appending `{name}.json` to it would 404.
        let direct = "https://github.com/o/r/releases/download/v1.0.0/console.json";
        assert_eq!(manifest_url_for(direct, "console"), direct);
    }

    #[test]
    fn find_project_code_dir_walks_up_and_stops_at_nearest() {
        let tmp = std::env::temp_dir().join(format!("code-install-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let outer = tmp.join("outer");
        let inner = outer.join("mid").join("deep");
        fs::create_dir_all(inner.join(".code")).unwrap();
        fs::create_dir_all(tmp.join("other").join(".code")).unwrap();

        // From deep inside, the nearest `.code` wins over any ancestor's.
        assert_eq!(
            crate::loader::find_project_code_dir(&inner),
            Some(inner.join(".code"))
        );
        // Walking up only ever finds ancestors' `.code` dirs — `inner`'s is
        // invisible from `outer`, which sits above it.
        assert_eq!(crate::loader::find_project_code_dir(&outer), None);
        // Unrelated trees do not leak in.
        assert_eq!(
            crate::loader::find_project_code_dir(&tmp.join("other")),
            Some(tmp.join("other").join(".code"))
        );
        assert_eq!(
            crate::loader::find_project_code_dir(&tmp.join("elsewhere")),
            None
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ensure_project_code_dir_creates_on_demand() {
        let tmp =
            std::env::temp_dir().join(format!("code-install-test-bare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let created = ensure_project_code_dir(&tmp).unwrap();
        assert_eq!(created, tmp.join(".code"));
        assert!(created.is_dir());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn verify_sha256_checks_real_files() {
        let tmp =
            std::env::temp_dir().join(format!("code-install-test-sha-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("payload.bin");
        fs::write(&f, b"hello, module").unwrap();
        let digest = sha256_of(&f).unwrap();
        assert_eq!(digest.len(), 64);
        assert!(verify_sha256(&f, &digest).unwrap());
        assert!(
            verify_sha256(&f, &digest.to_uppercase()).unwrap(),
            "hex case-insensitive"
        );
        assert!(!verify_sha256(&f, &"0".repeat(64)).unwrap());
        let _ = fs::remove_dir_all(&tmp);
    }
}
