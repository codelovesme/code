// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Resolves `link` statements into `Import`s, before either output mode sees
//! the program.
//!
//! This is the whole of module resolution — path lookup, recursion, cycle
//! detection, working out what a module exports — and it is pure AST work.
//! That placement is deliberate: every other feature in this language needed
//! parallel work in `interpreter.rs` and `codegen.rs`, but here the expensive
//! part is written once and both backends receive a program in which `Link`
//! no longer appears.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ast::{Body, NativeFormat, Program, Span, Stmt};
use crate::{lexer, parser, span};

/// What a module reference resolved to.
///
/// An enum with one variant rather than a plain `(identity, text)` pair: a
/// linked module will eventually be allowed to be a *native* one — compiled
/// by `code` itself or by another language — and that variant carries a path
/// and a library kind rather than source text. Shaping the return type for it
/// now means adding it later doesn't change this trait's signature.
pub enum ResolvedModule {
    /// A `.code` module, to be parsed and inlined.
    Source { identity: String, text: String },
    /// A native module (`.so` or `.a`) — see `docs/todo/native-module-linking.md`
    /// and `code_abi.h`. Carries a real filesystem path (not source text):
    /// loading it means `dlopen` or a `cc`-time link, done by the
    /// interpreter/codegen, not here — this module stays pure AST/path work,
    /// like the `Source` case. `format` distinguishes the two — see
    /// `ast::NativeFormat`.
    Native {
        identity: String,
        path: String,
        format: NativeFormat,
    },
}

/// Where module source comes from. Abstracted so the loader is not tied to a
/// filesystem — the same reason the old language did it, though the one host
/// that needs it today (`crates/code-wasm`) deliberately doesn't support
/// `link` at all and uses [`NoModules`].
pub trait ModuleResolver {
    /// Resolve the program being run. `identity` uniquely names it and is
    /// what relative links inside it resolve against.
    fn resolve_entry(&self, entry: &str) -> Result<ResolvedModule, String>;

    /// Resolve `module_ref` as written inside the module identified by
    /// `from_identity`.
    fn resolve(&self, from_identity: &str, module_ref: &str) -> Result<ResolvedModule, String>;
}

/// Reads modules from the real filesystem. A reference resolves against a
/// short, fixed search path — the script's own directory first, then the
/// nearest project's `.code/modules/`, then `$CODE_MODULE_PATH`, then
/// `~/.code/modules/` (see `docs/todo/community-modules.md`, "Loader:
/// fallback chain") — so where a module comes from is answerable by looking
/// at the script, its lockfile, and those four fixed places.
pub struct FilesystemResolver;

/// Which artifact a module *identity* — `link "math"`, no extension, no
/// path — resolves to (ticket 142). A `.code` file of that name always
/// wins; only when there is none is the name a native module, and then the
/// kind of build decides which file of it is meant. Literal `.so` / `.a`
/// paths are never touched by this: they are exactly what they say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkPolicy {
    /// Linked into the program: `<name>-linux-x86_64.a` (and its `.libs`).
    /// A native executable's default.
    Static,
    /// Opened beside the program: `<name>-linux-x86_64.so`. The
    /// interpreter's, a held application's (its modules are the host's),
    /// and any build asked for it.
    Dynamic,
    /// The browser half: `<name>-wasm32.a`.
    Wasm,
    /// Whichever is there, static first — for reading a program
    /// (`code check`) rather than building one.
    Any,
}

impl LinkPolicy {
    /// What a build of `target` links module identities as, unless
    /// `CODE_LINK=static|dynamic` (what `code build --link` sets) says
    /// otherwise for a native build. A shared library is dynamic by
    /// default: one held by a host uses the host's modules (ticket 143).
    #[cfg(feature = "llvm")]
    pub fn for_target(target: crate::BuildTarget) -> LinkPolicy {
        use crate::BuildTarget;
        match target {
            BuildTarget::Wasm => LinkPolicy::Wasm,
            _ => match std::env::var("CODE_LINK").as_deref() {
                Ok("static") => LinkPolicy::Static,
                Ok("dynamic") => LinkPolicy::Dynamic,
                _ => match target {
                    BuildTarget::Shared => LinkPolicy::Dynamic,
                    _ => LinkPolicy::Static,
                },
            },
        }
    }

    /// The file names an identity may be installed or vendored as, in the
    /// order they are tried.
    pub(crate) fn candidates(self, name: &str) -> Vec<String> {
        let platform = native_platform();
        let statik = vec![format!("{name}-{platform}.a"), format!("{name}.a")];
        let shared = vec![format!("{name}-{platform}.so"), format!("{name}.so")];
        match self {
            LinkPolicy::Static => statik,
            LinkPolicy::Dynamic => shared,
            LinkPolicy::Wasm => vec![format!("{name}-wasm32.a")],
            LinkPolicy::Any => statik.into_iter().chain(shared).collect(),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            LinkPolicy::Static => "a native archive (.a)",
            LinkPolicy::Dynamic => "a shared library (.so)",
            LinkPolicy::Wasm => "a browser archive (wasm32 .a)",
            LinkPolicy::Any => "a native archive or shared library",
        }
    }

    fn hint(self, name: &str) -> String {
        match self {
            LinkPolicy::Static => format!(
                "install a release that carries native archives (`code install {name}`; \
                 releases before they existed have only the .so), or link it dynamically \
                 (`code build --link dynamic`)"
            ),
            LinkPolicy::Dynamic | LinkPolicy::Any => format!("install it: `code install {name}`"),
            LinkPolicy::Wasm => {
                format!("install it for the page: `code install {name} --platform wasm32`")
            }
        }
    }
}

/// This machine's platform name, as release assets spell it.
fn native_platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "x86_64") => "macos-x86_64",
        ("macos", "aarch64") => "macos-aarch64",
        _ => "unknown",
    }
}

/// [`FilesystemResolver`], with module identities linked as `policy` says.
pub struct PolicyResolver(pub LinkPolicy);

impl ModuleResolver for PolicyResolver {
    fn resolve_entry(&self, entry: &str) -> Result<ResolvedModule, String> {
        FilesystemResolver.resolve_entry(entry)
    }

    fn resolve(&self, from_identity: &str, module_ref: &str) -> Result<ResolvedModule, String> {
        FilesystemResolver::resolve_with(from_identity, module_ref, self.0)
    }
}

/// The directory installed modules live in under a `.code` directory.
pub const MODULES_DIR: &str = "modules";

impl FilesystemResolver {
    fn read(path: &Path) -> Result<ResolvedModule, String> {
        let canonical = crate::paths::canonical(path)
            .map_err(|e| format!("cannot resolve '{}': {e}", path.display()))?;
        let text = fs::read_to_string(&canonical)
            .map_err(|e| format!("cannot read '{}': {e}", canonical.display()))?;
        Ok(ResolvedModule::Source {
            identity: canonical.display().to_string(),
            text,
        })
    }

    /// The ordered roots a `module_ref` is looked up under, for a link made
    /// from a file in `base`:
    ///
    /// 1. `base` itself — explicit wins, unchanged from the original
    ///    script-directory-only behaviour;
    /// 2. the nearest ancestor's `.code/modules/` (walk up, like
    ///    `node_modules`) — where `code install` lays bytes down;
    /// 3. each `$CODE_MODULE_PATH` entry (separated as `PATH` is: `:`, or
    ///    `;` on Windows) — unusual setups;
    /// 4. `~/.code/modules/` — globally installed modules.
    fn candidate_roots(base: &Path) -> Vec<PathBuf> {
        let mut roots = vec![base.to_path_buf()];
        if let Some(code_dir) = find_project_code_dir(base) {
            roots.push(code_dir.join(MODULES_DIR));
        }
        if let Some(var) = std::env::var_os("CODE_MODULE_PATH") {
            roots.extend(std::env::split_paths(&var).filter(|d| !d.as_os_str().is_empty()));
        }
        if let Some(home) = crate::paths::home() {
            roots.push(home.join(".code").join(MODULES_DIR));
        }
        roots
    }

    /// The first existing candidate for a native module reference, canonical
    /// (absolute, symlink-free) — `canonicalize` doubles as the existence
    /// test. Two shapes are tried per root:
    ///
    /// - `<root>/<ref>` verbatim — vendored copies next to the script, or a
    ///   flat `modules/` dir holding bare asset names;
    /// - the *installed* layout `<root>/<name>/<version>/<asset>` — where
    ///   `code install` lays bytes down. A bare asset name is mapped to its
    ///   pinned location through the project's lockfile, which is the single
    ///   source of truth for "what is installed here"; without an entry the
    ///   layout lookup has nothing to go on and simply does not apply.
    #[cfg(feature = "install")]
    fn locate_native(base: &Path, module_ref: &str) -> Option<PathBuf> {
        Self::locate_native_inner(base, module_ref)
    }

    /// Same as [`Self::locate_native`] minus the installed-layout step — the
    /// shape a build without the installer feature can still resolve.
    #[cfg(not(feature = "install"))]
    fn locate_native(base: &Path, module_ref: &str) -> Option<PathBuf> {
        Self::locate_native_inner(base, module_ref)
    }

    /// In order: the script's own directory, then the project's
    /// `.code/modules/` — verbatim, then through the lockfile's pinned
    /// layout — and only then `$CODE_MODULE_PATH` and `~/.code/modules/`.
    ///
    /// The pin is asked before the later roots on purpose. It used to come
    /// after *every* root's verbatim spelling, the global one included, so a
    /// flat `~/.code/modules/mongodb.so` from two weeks earlier quietly
    /// replaced every project's pin of `mongodb` (found 2026-10-01; see
    /// `tests/module_resolution_chain.rs`,
    /// `a_pinned_module_wins_over_a_global_copy_of_the_same_name`). A pin is
    /// the project saying which bytes it means; a global copy is a fallback
    /// for a project that says nothing.
    fn locate_native_inner(base: &Path, module_ref: &str) -> Option<PathBuf> {
        let roots = Self::candidate_roots(base);
        let project = find_project_code_dir(base).map(|dir| dir.join(MODULES_DIR));
        // The script directory, and the project's own modules directory.
        let own = 1 + usize::from(project.is_some());
        for root in roots.iter().take(own) {
            if let Ok(canonical) = crate::paths::canonical(root.join(module_ref)) {
                return Some(canonical);
            }
        }
        if let Some(pinned) = Self::locate_pinned(base, module_ref) {
            return Some(pinned);
        }
        for root in roots.iter().skip(own) {
            if let Ok(canonical) = crate::paths::canonical(root.join(module_ref)) {
                return Some(canonical);
            }
        }
        None
    }

    /// The lockfile's pinned location for `module_ref`, when the project
    /// has one: `<root>/<name>/<version>/<asset>` under the project's
    /// `.code/modules/`, then the global one.
    #[cfg(feature = "install")]
    fn locate_pinned(base: &Path, module_ref: &str) -> Option<PathBuf> {
        let file_name = Path::new(module_ref).file_name().and_then(|n| n.to_str())?;
        let code_dir = find_project_code_dir(base)?;
        let lock_path = code_dir.join(crate::module_install::LOCK_FILE_NAME);
        let text = fs::read_to_string(&lock_path).ok()?;
        let lock: crate::module_install::Lockfile = serde_json::from_str(&text).ok()?;
        for entry in lock.modules.values() {
            // `link` may name the pinned asset outright
            // (`console-linux-x86_64.so`) or, more cleanly, just the
            // module with a native extension (`console.so` / `console.a`):
            // the lockfile already says which asset that is on this
            // platform, so the platform suffix need not be written by hand.
            let asset_ext = Path::new(&entry.asset)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            let by_module_name = format!("{}.{asset_ext}", entry.name);
            // Or its native archive, pinned beside it (ticket 142): by its
            // asset name, or `<module>.a` for a native build.
            let archive = entry.static_archive.as_ref().map(|a| a.asset.as_str());
            let is_archive = archive == Some(file_name)
                || (archive.is_some() && format!("{}.a", entry.name) == file_name);
            let asset = if is_archive {
                archive.expect("checked just above")
            } else if entry.asset == file_name || by_module_name == file_name {
                entry.asset.as_str()
            } else {
                continue;
            };
            for root in [
                Some(code_dir.join(MODULES_DIR)),
                crate::module_install::global_code_dir().map(|g| g.join(MODULES_DIR)),
            ]
            .into_iter()
            .flatten()
            {
                let candidate = root.join(&entry.name).join(&entry.version).join(asset);
                if let Ok(canonical) = crate::paths::canonical(&candidate) {
                    return Some(canonical);
                }
            }
        }
        None
    }

    #[cfg(not(feature = "install"))]
    fn locate_pinned(_base: &Path, _module_ref: &str) -> Option<PathBuf> {
        None
    }

    /// What the failure message shows instead of a bare "not found": every
    /// root that was tried, so the answer to "where did it look?" is right
    /// there in the error.
    fn searched_list(base: &Path) -> String {
        Self::candidate_roots(base)
            .iter()
            .map(|r| format!("'{}'", r.display()))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// While a lock entry pins the resolved bytes, re-check their sha256
    /// before handing them to either backend — a tampered or replaced `.so`
    /// fails loudly instead of loading (`docs/todo/community-modules.md`:
    /// "Verification"). Gated on `install` because parsing the lockfile
    /// needs serde; without the feature there is no installer, hence no
    /// lockfile, hence nothing to verify.
    #[cfg(feature = "install")]
    fn verify_locked_module(base: &Path, resolved: &Path) -> Result<(), String> {
        let Some(code_dir) = find_project_code_dir(base) else {
            return Ok(());
        };
        let lock_path = code_dir.join(crate::module_install::LOCK_FILE_NAME);
        let text = match fs::read_to_string(&lock_path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("cannot read '{}': {e}", lock_path.display())),
        };
        let lock: crate::module_install::Lockfile = serde_json::from_str(&text)
            .map_err(|e| format!("malformed lockfile '{}': {e}", lock_path.display()))?;

        let file_name = resolved.file_name().and_then(|n| n.to_str()).unwrap_or("");
        for entry in lock.modules.values() {
            // The `.so`, or the native archive pinned beside it (ticket 142).
            let pinned = if entry.asset == file_name {
                entry.sha256.as_str()
            } else if let Some(archive) = entry
                .static_archive
                .as_ref()
                .filter(|archive| archive.asset == file_name)
            {
                archive.sha256.as_str()
            } else {
                continue;
            };
            // Enforce only for bytes that actually sit in an install
            // location for this entry — a same-named file elsewhere (a
            // vendored copy next to the script) is deliberate and unpinned.
            // Roots are canonicalized when they exist so a symlinked HOME
            // cannot quietly defeat the check.
            let roots: Vec<PathBuf> = [
                Some(code_dir.join(MODULES_DIR)),
                crate::module_install::global_code_dir().map(|g| g.join(MODULES_DIR)),
            ]
            .into_iter()
            .flatten()
            .map(|root| crate::paths::canonical(&root).unwrap_or(root))
            .collect();
            let under_install = roots
                .iter()
                .any(|root| resolved.starts_with(root.join(&entry.name).join(&entry.version)));
            if !under_install {
                continue;
            }
            if !crate::module_install::verify_sha256(resolved, pinned)? {
                return Err(format!(
                    "refusing to load '{}': it does not match the sha256 pinned in '{}' — \
                     re-run `code install {}`",
                    resolved.display(),
                    lock_path.display(),
                    entry.name
                ));
            }
            return Ok(());
        }
        Ok(())
    }
}

impl ModuleResolver for FilesystemResolver {
    fn resolve_entry(&self, entry: &str) -> Result<ResolvedModule, String> {
        Self::read(Path::new(entry))
    }

    /// The interpreter's view: a module identity is the `.so`.
    fn resolve(&self, from_identity: &str, module_ref: &str) -> Result<ResolvedModule, String> {
        FilesystemResolver::resolve_with(from_identity, module_ref, LinkPolicy::Dynamic)
    }
}

impl FilesystemResolver {
    /// `resolve`, with module identities linked as `policy` says.
    pub fn resolve_with(
        from_identity: &str,
        module_ref: &str,
        policy: LinkPolicy,
    ) -> Result<ResolvedModule, String> {
        let base = Path::new(from_identity)
            .parent()
            .unwrap_or_else(|| Path::new("."));

        // Format decided by extension (docs/todo/native-module-linking.md):
        // `.so` loads (both output modes, via dlopen — never `cc`-time
        // static linking, see runtime.c's `code_native_open`). `.a` resolves
        // here too (both modes see the same AST either way — see
        // `ast::NativeFormat`), but only `code build` can actually link one;
        // `interpreter.rs` refuses a `Static` `ImportNative` outright.
        // `.wasm` is named in the todo doc as a future format, not built yet.
        if let Some(ext) = Path::new(module_ref).extension().and_then(|e| e.to_str()) {
            if ext == "so" {
                let canonical = Self::locate_native(base, module_ref).ok_or_else(|| {
                    format!(
                        "cannot resolve module '{module_ref}' from '{from_identity}' \
                         (looked in: {})",
                        Self::searched_list(base)
                    )
                })?;
                #[cfg(feature = "install")]
                Self::verify_locked_module(base, &canonical)?;
                return Ok(ResolvedModule::Native {
                    identity: canonical.display().to_string(),
                    path: canonical.display().to_string(),
                    format: NativeFormat::Dynamic,
                });
            }
            if ext == "a" {
                let canonical = Self::locate_native(base, module_ref).ok_or_else(|| {
                    format!(
                        "cannot resolve module '{module_ref}' from '{from_identity}' \
                         (looked in: {})",
                        Self::searched_list(base)
                    )
                })?;
                #[cfg(feature = "install")]
                Self::verify_locked_module(base, &canonical)?;
                let path = canonical.display().to_string();
                let symbols = static_module_symbols(&path)?;
                return Ok(ResolvedModule::Native {
                    identity: path.clone(),
                    path,
                    format: NativeFormat::Static {
                        prefix: symbols.prefix,
                        has_vars: symbols.has_vars,
                        has_inbound: symbols.has_inbound,
                        has_reply: symbols.has_reply,
                        has_reply_to: symbols.has_reply_to,
                        has_instances: symbols.has_instances,
                        has_instance_inbound: symbols.has_instance_inbound,
                        stateless: symbols.stateless,
                        has_serving: symbols.has_serving,
                    },
                });
            }
            if ext == "wasm" {
                return Err(format!(
                    "cannot link '{module_ref}': .{ext} native modules aren't supported yet \
                     (see docs/todo/native-module-linking.md) — only .so, .a and .code are"
                ));
            }
        }

        if let Some(source) = Self::source_file(base, module_ref) {
            return Self::read(&source);
        }
        // No source of that name: a bare name is a native module's
        // identity, and the build decides which of its files is meant.
        if is_identity(module_ref) {
            return Self::resolve_identity(from_identity, base, module_ref, policy);
        }
        Err(format!(
            "cannot resolve module '{module_ref}' from '{from_identity}' (looked in: {})",
            Self::searched_list(base)
        ))
    }

    /// The `.code` file a link made in `base` reaches, if it reaches one.
    pub fn source_file(base: &Path, module_ref: &str) -> Option<PathBuf> {
        // The `.code` extension is optional, so `link "modules/shared_values"`
        // and `link "modules/shared_values.code"` name the same file.
        Self::candidate_roots(base)
            .into_iter()
            .flat_map(|root| {
                [
                    root.join(module_ref),
                    root.join(format!("{module_ref}.code")),
                ]
            })
            .find(|file| file.is_file())
    }

    /// The native module a link made in `base` reaches, if it is there. The
    /// file is only found, not read: this is for whoever wants what is known
    /// *of* a module, and not to load it.
    pub fn native_file(base: &Path, module_ref: &str) -> Option<PathBuf> {
        if is_identity(module_ref) {
            let names = LinkPolicy::Any.candidates(module_ref);
            return names
                .iter()
                .find_map(|name| Self::locate_native(base, name));
        }
        let extension = Path::new(module_ref).extension()?.to_str()?;
        matches!(extension, "so" | "a")
            .then(|| Self::locate_native(base, module_ref))
            .flatten()
    }

    /// `link "math"` with no `math.code` anywhere: the first of the files
    /// `policy` names that is vendored, installed (through the lock) or
    /// global, resolved exactly as if its path had been written. Never a
    /// different kind than asked for — a static build with only the `.so`
    /// installed is an error that says so, not a quiet dynamic link.
    fn resolve_identity(
        from_identity: &str,
        base: &Path,
        name: &str,
        policy: LinkPolicy,
    ) -> Result<ResolvedModule, String> {
        let candidates = policy.candidates(name);
        for candidate in &candidates {
            if let Some(found) = Self::locate_native(base, candidate) {
                return Self::resolve_with(from_identity, &found.display().to_string(), policy);
            }
        }
        Err(format!(
            "cannot link module '{name}' from '{from_identity}': this build links it as {} \
             and none is there (looked for {} in: {}) — {}",
            policy.describe(),
            candidates.join(", "),
            Self::searched_list(base),
            policy.hint(name)
        ))
    }
}

/// Whether `module_ref` is a module identity — a plain name such as
/// `math` or `json_store` — rather than a path or a file name.
pub(crate) fn is_identity(module_ref: &str) -> bool {
    !module_ref.is_empty()
        && module_ref
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The nearest ancestor of `dir` (including itself) containing a `.code`
/// directory — the project boundary for installed modules. Walk-up semantics
/// per `docs/todo/community-modules.md`: stop at the nearest `.code/`, like
/// `node_modules` resolution stops at the nearest `package.json`. Shared by
/// the resolver's fallback chain and `module_install`'s layout, so the two
/// can never disagree about what "this project" means.
pub fn find_project_code_dir(dir: &Path) -> Option<PathBuf> {
    let mut cursor = Some(dir);
    while let Some(d) = cursor {
        let candidate = d.join(".code");
        if candidate.is_dir() {
            return Some(candidate);
        }
        cursor = d.parent();
    }
    None
}

/// Finds a `.a` module's chosen prefix by reading its symbol table with
/// `nm` — the only way to discover it, since (unlike `.so`'s fixed
/// `code_module_dispatch`, resolved per-handle at `dlopen` time) a `.a`'s
/// entry points must be uniquely named to survive being linked into one
/// flat symbol table alongside every other `.a` in the same program (see
/// `code_abi.h`'s "`.a` static modules" section). Returns the prefix and
/// whether `<prefix>_code_module_vars` and `<prefix>_code_module_set_inbound`
/// are also present (both optional, exactly
/// like `.so`'s `code_module_vars`).
///
/// Read-only introspection, run at `link` time in both output modes (a
/// `code run` of a program that links a `.a` still fails, but from
/// `interpreter.rs` refusing a `Static` `ImportNative`, not from a missing
/// prefix) — consistent with the project's existing reliance on a system
/// toolchain (`cc`); `nm` ships with the same binutils.
/// The archive's defined global symbols, as `nm` prints them.
///
/// Two readers, tried in order, because one archive format is not the only
/// one now. The system `nm` handles a native `.a`; it does not recognise a
/// wasm object at all. `llvm-nm` reads both, and is what a wasm toolchain
/// already has.
///
/// **An empty result counts as a failure**, and that is the whole subtlety
/// here. GNU `nm` on an archive of wasm members prints "file format not
/// recognized" to stderr and still **exits zero** — so a status check alone
/// falls through with no symbols, and the caller reports a module missing
/// its dispatch export when the truth is that nothing could read it. A `.a`
/// with no global symbols at all is not a usable module either, so treating
/// the two the same costs nothing.
///
/// The error names both attempts. A missing symbol reader is a toolchain
/// problem, and being told only about the second one would send someone
/// looking in the wrong place.
/// The defined symbols an archive lists in its own index, without asking a
/// tool for them.
///
/// `ar` writes a symbol index as the archive's first member — a map from every
/// defined external symbol to the member defining it — and that is precisely
/// the list wanted here. Reading it directly matters because the alternative
/// does not work: GNU `nm` cannot read wasm objects, and rather than failing
/// it prints "file format not recognized" and *exits zero*, which once cost a
/// long hunt for a missing export the module plainly had. `llvm-nm` can read
/// them but is not reliably installed under that name; on Debian it arrives
/// as `llvm-nm-19`. The index is the same handful of bytes in either case.
///
/// `None` for anything unexpected — no index, an old BSD `__.SYMDEF`, a
/// truncated header — and then the `nm` path below still gets its turn.
fn archive_index_symbols(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if !bytes.starts_with(b"!<arch>\n") {
        return None;
    }
    let header = bytes.get(8..68)?;
    let name = std::str::from_utf8(&header[..16]).ok()?.trim_end();
    // Sizes in an `ar` header are decimal text, space-padded.
    let size: usize = std::str::from_utf8(&header[48..58])
        .ok()?
        .trim_end()
        .parse()
        .ok()?;
    let data = bytes.get(68..68 + size)?;
    // BSD (macOS) archives name a member `#1/<n>`, its name the first n
    // bytes of its data, and their index is `__.SYMDEF…`.
    if let Some(len) = name.strip_prefix("#1/") {
        let len: usize = len.parse().ok()?;
        let long = std::str::from_utf8(data.get(..len)?).ok()?;
        let long = long.trim_end_matches('\0');
        return bsd_index_symbols(long, data.get(len..)?);
    }
    if name.starts_with("__.SYMDEF") {
        return bsd_index_symbols(name, data);
    }

    // "/" is the 32-bit index, "/SYM64/" the same thing with 64-bit offsets;
    // both are a count, that many offsets, then the names.
    let width = match name {
        "/" => 4,
        "/SYM64/" => 8,
        _ => return None,
    };
    let count = match width {
        4 => u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize,
        _ => u64::from_be_bytes(data.get(..8)?.try_into().ok()?) as usize,
    };
    let names = data.get(width * (count + 1)..)?;
    let text = names
        .split(|b| *b == 0)
        .take(count)
        .filter_map(|n| std::str::from_utf8(n).ok())
        .collect::<Vec<_>>()
        .join("\n");
    text.split_whitespace().next()?;
    Some(text)
}

/// The names in a BSD `__.SYMDEF` index: the byte size of its entries, that
/// many (name offset, member offset) pairs, the byte size of the names, and
/// the names. `__.SYMDEF_64` widens every number to eight bytes. Little-endian,
/// as every machine writing one now is.
fn bsd_index_symbols(name: &str, data: &[u8]) -> Option<String> {
    if !name.starts_with("__.SYMDEF") {
        return None;
    }
    let width = if name.starts_with("__.SYMDEF_64") {
        8
    } else {
        4
    };
    let number = |at: usize| -> Option<usize> {
        let b = data.get(at..at + width)?;
        Some(if width == 4 {
            u32::from_le_bytes(b.try_into().ok()?) as usize
        } else {
            u64::from_le_bytes(b.try_into().ok()?) as usize
        })
    };
    let entries = number(0)?;
    let strings_at = width + entries + width;
    let strings_len = number(width + entries)?;
    let strings = data.get(strings_at..strings_at + strings_len)?;
    let mut names: Vec<&str> = (0..entries / (2 * width))
        .filter_map(|i| {
            let offset = number(width + i * 2 * width)?;
            let rest = strings.get(offset..)?;
            let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
            std::str::from_utf8(&rest[..end]).ok()
        })
        .collect();
    names.dedup();
    let text = names.join("\n");
    text.split_whitespace().next()?;
    Some(text)
}

/// Every `nm` worth trying, in order.
///
/// `llvm-nm` is the one that can read a wasm object, and it is not reliably
/// installed under that name: Debian ships it as `llvm-nm-19`. Rather than
/// pick a version, take whatever is on PATH — the alternative is an error
/// telling someone a module is missing an export it plainly has.
fn nm_candidates() -> Vec<String> {
    let mut tools = vec!["nm".to_string(), "llvm-nm".to_string()];
    if let Some(path) = std::env::var_os("PATH") {
        let mut versioned: Vec<String> = std::env::split_paths(&path)
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with("llvm-nm-"))
            .collect();
        // Newest first, so a machine with several picks the one most likely
        // to know the newest object format.
        versioned.sort();
        versioned.dedup();
        versioned.reverse();
        tools.extend(versioned);
    }
    tools
}

fn read_defined_symbols(path: &str) -> Result<String, String> {
    if let Some(text) = archive_index_symbols(path) {
        return Ok(text);
    }
    let mut why = Vec::new();
    for tool in nm_candidates() {
        let tool = tool.as_str();
        match Command::new(tool)
            .arg("--defined-only")
            .arg("-g")
            .arg(path)
            .output()
        {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                if text.split_whitespace().next().is_some() {
                    return Ok(text);
                }
                why.push(format!(
                    "{tool} read no symbols{}",
                    match String::from_utf8_lossy(&output.stderr).trim() {
                        "" => String::new(),
                        e => format!(" ({e})"),
                    }
                ));
            }
            Ok(output) => why.push(format!(
                "{tool} exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            Err(e) => why.push(format!("failed to run {tool}: {e}")),
        }
    }
    Err(format!(
        "cannot read symbols of '{path}': {}",
        why.join("; ")
    ))
}

/// Whether an archive holds WebAssembly objects (`\0asm`), not native ones.
fn is_wasm_archive(path: &str) -> bool {
    std::fs::read(path).is_ok_and(|bytes| bytes.windows(8).any(|w| w == b"\0asm\x01\0\0\0"))
}

/// What `nm` says a `.a` module exports, beyond its prefix.
struct StaticSymbols {
    prefix: String,
    has_vars: bool,
    has_inbound: bool,
    has_reply: bool,
    has_reply_to: bool,
    has_instances: bool,
    has_instance_inbound: bool,
    stateless: bool,
    has_serving: bool,
}

fn static_module_symbols(path: &str) -> Result<StaticSymbols, String> {
    let text = read_defined_symbols(path)?;
    // Mach-O puts an underscore in front of every C name; the names a module
    // exports are the C ones. A wasm archive's are as written.
    let mach_o = cfg!(target_os = "macos") && !is_wasm_archive(path);
    let names: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .map(|name| match name.strip_prefix('_') {
            Some(c_name) if mach_o => c_name,
            _ => name,
        })
        .collect();

    let suffix = "_code_module_dispatch";
    let matches: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| *name != suffix && name.ends_with(suffix))
        .collect();
    let prefix = match matches.as_slice() {
        [] => {
            return Err(format!(
                "cannot link '{path}': no symbol ending in '{suffix}' found — a .a module must \
                 export '<prefix>{suffix}' (see code_abi.h's \".a static modules\" section)"
            ));
        }
        [name] => name.trim_end_matches(suffix).to_string(),
        _ => {
            return Err(format!(
                "cannot link '{path}': more than one symbol ends in '{suffix}' ({}) — a .a \
                 module's prefix must be unique",
                matches.join(", ")
            ));
        }
    };

    let version_symbol = format!("{prefix}_code_module_abi_version");
    if !names.contains(&version_symbol.as_str()) {
        return Err(format!(
            "cannot link '{path}': missing '{version_symbol}' (found '{prefix}{suffix}', but a \
             .a module needs both)"
        ));
    }
    let has = |entry: &str| names.contains(&format!("{prefix}_code_module_{entry}").as_str());
    Ok(StaticSymbols {
        has_vars: has("vars"),
        has_inbound: has("set_inbound"),
        has_reply: has("inbound_reply"),
        has_reply_to: has("set_inbound_to") && has("inbound_reply_to"),
        has_instances: has("instance_new") && has("instance_dispatch"),
        has_instance_inbound: has("instance_set_inbound"),
        stateless: has("stateless"),
        has_serving: has("serving"),
        prefix,
    })
}

/// A resolver for hosts with no module story at all — the wasm playground.
/// Running the entry program works; any `link` in it is refused with a reason
/// rather than a missing-file error.
pub struct NoModules {
    pub entry_identity: String,
    pub entry_text: String,
}

impl ModuleResolver for NoModules {
    fn resolve_entry(&self, _entry: &str) -> Result<ResolvedModule, String> {
        Ok(ResolvedModule::Source {
            identity: self.entry_identity.clone(),
            text: self.entry_text.clone(),
        })
    }

    fn resolve(&self, _from: &str, module_ref: &str) -> Result<ResolvedModule, String> {
        Err(format!(
            "cannot link '{module_ref}': modules are not available in this environment"
        ))
    }
}

/// A module identity, shortened for reading. Identities are canonical
/// absolute paths because that is what cycle detection and relative
/// resolution need — but an absolute path is mostly noise in an error
/// message, so anything under the working directory is shown relative to it,
/// the way a compiler normally echoes the path you gave it. Falls back to the
/// full identity whenever that isn't possible: a module in another directory,
/// or a host with no working directory at all (wasm).
///
/// The working directory is tried as given and as made whole: an identity is
/// canonical, and the directory may be named another way — through a
/// symlink, or on Windows by its short name (`C:\Users\RUNNER~1`).
pub(crate) fn display_path(identity: &str) -> &str {
    if let Ok(cwd) = std::env::current_dir() {
        let whole = crate::paths::canonical(&cwd).ok();
        for dir in std::iter::once(cwd.as_path()).chain(whole.as_deref()) {
            if let Some(shown) = Path::new(identity)
                .strip_prefix(dir)
                .ok()
                .and_then(Path::to_str)
            {
                return shown;
            }
        }
    }
    identity
}

/// Load `entry` through `resolver`, returning a program with no `Link` left
/// in it.
pub fn load(entry: &str, resolver: &dyn ModuleResolver) -> Result<Program, String> {
    load_located(entry, resolver).map_err(|error| error.message)
}

/// Why a program could not be read, and where.
#[derive(Debug, Clone)]
pub struct LoadError {
    /// What to print: the place is in it, drawn under its line.
    pub message: String,
    /// The same place as data, for a tool to read.
    pub place: Option<(Span, span::Origin)>,
}

impl From<String> for LoadError {
    fn from(message: String) -> Self {
        LoadError {
            message,
            place: None,
        }
    }
}

/// `load`, saying where it failed as data too.
pub fn load_located(entry: &str, resolver: &dyn ModuleResolver) -> Result<Program, LoadError> {
    // The program being run is always `.code` source — a native module can
    // only ever be a `link` target, never the entry point.
    let ResolvedModule::Source { identity, text } = resolver.resolve_entry(entry)? else {
        return Err(format!("'{entry}' is a native module — it cannot be run directly").into());
    };
    let mut loader = Loader {
        resolver,
        next_file: 1,
        // The entry goes on the stack too, so a module that links the program
        // back is caught as a cycle rather than loaded a second time.
        visiting: vec![identity.clone()],
    };
    loader.load_source(&identity, &text)
}

struct Loader<'a> {
    resolver: &'a dyn ModuleResolver,
    /// The number the next folded-in file gets. The entry is 0, so this
    /// starts at 1 — see `Stmt::Import`'s `file`.
    next_file: usize,
    /// Identities currently being loaded, outermost first. A reference that
    /// is already in here is a cycle; keeping the whole stack rather than a
    /// `HashSet` is what lets the error name the loop.
    visiting: Vec<String>,
}

/// Why a `link` could not be followed.
enum LinkRefused {
    /// For something about the `link` itself, which is where to point.
    Here(String),
    /// For something in the file it names, which says its own place.
    Inside(LoadError),
}

impl Loader<'_> {
    fn load_source(&mut self, identity: &str, text: &str) -> Result<Program, LoadError> {
        // The only place that holds a module's source text *and* the name to
        // call it by, so it is where a located error becomes a rendered one.
        // Both backends see plain strings from here on — see `span`'s doc
        // comment.
        let shown = display_path(identity);
        let refuse = |at: Option<u32>, message: &str| LoadError {
            message: span::render(text, shown, at, message),
            place: at.map(|at| {
                let origin = span::Origin {
                    file: shown.to_string(),
                    source: text.into(),
                };
                // The character there, unless the line or the file ends first.
                let ends = matches!(text.chars().nth(at as usize), None | Some('\n'));
                (Span::new(at, at + u32::from(!ends)), origin)
            }),
        };
        let locate = |e: span::Located| refuse(e.at, &e.msg);
        let lexed = lexer::tokenize(text).map_err(locate)?;
        let program = parser::parse(&lexed).map_err(locate)?;

        let mut statements = Vec::with_capacity(program.statements.len());
        for (i, stmt) in program.statements.into_iter().enumerate() {
            // Only the top level is scanned, never inside a block — the
            // parser guarantees `link` appears nowhere else.
            match stmt {
                Stmt::Link { path, alias } => {
                    let link = self
                        .resolve_link(identity, &path, alias)
                        .map_err(|refused| match refused {
                            LinkRefused::Here(message) => {
                                refuse(program.starts.get(i).copied(), &message)
                            }
                            LinkRefused::Inside(error) => error,
                        })?;
                    statements.push(link);
                }
                other => statements.push(other),
            }
        }
        // One statement in, one statement out — a `Link` becomes an
        // `Import` in place — so the parser's offsets stay parallel.
        Ok(Program {
            statements,
            starts: program.starts,
            type_names: program.type_names,
            origin: Some(span::Origin {
                file: shown.to_string(),
                source: text.into(),
            }),
        })
    }

    fn resolve_link(
        &mut self,
        from_identity: &str,
        path: &str,
        alias: Option<String>,
    ) -> Result<Stmt, LinkRefused> {
        let resolved = self
            .resolver
            .resolve(from_identity, path)
            .map_err(LinkRefused::Here)?;
        let (identity, text) = match resolved {
            ResolvedModule::Source { identity, text } => (identity, text),
            ResolvedModule::Native {
                path: native_path,
                format,
                ..
            } => {
                let alias = alias.ok_or_else(|| {
                    LinkRefused::Here(format!(
                        "link \"{path}\" needs an alias (e.g. link \"{path}\" as m) — \
                         nothing else could name it in 'emit ... to <name>'"
                    ))
                })?;
                return Ok(Stmt::ImportNative {
                    alias,
                    path: native_path,
                    format,
                });
            }
        };

        if self.visiting.iter().any(|seen| seen == &identity) {
            let mut chain: Vec<&str> = self.visiting.iter().map(String::as_str).collect();
            chain.push(&identity);
            return Err(LinkRefused::Here(format!(
                "circular link: {}",
                chain.join(" -> ")
            )));
        }

        self.visiting.push(identity.clone());
        let loaded = self.load_source(&identity, &text);
        self.visiting.pop();
        let module = loaded.map_err(LinkRefused::Inside)?;
        let origin = module.origin.ok_or_else(|| {
            let message =
                format!("internal error: linked source module '{identity}' has no origin");
            LinkRefused::Inside(message.into())
        })?;

        // Taken *after* the body is loaded, so a file's own links are
        // numbered before it is. Any unique number would do — the world it
        // names is found by this number, not by where it sits.
        let file = self.next_file;
        self.next_file += 1;
        Ok(Stmt::Import {
            alias,
            body: Body {
                statements: module.statements,
                starts: module.starts,
                type_names: module.type_names,
            },
            file,
            origin,
        })
    }
}
