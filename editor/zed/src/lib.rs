// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Tells Zed how to start Code's language server.

use zed_extension_api::{self as zed, settings::LspSettings, LanguageServerId, Result, Worktree};

struct Code;

impl zed::Extension for Code {
    fn new() -> Self {
        Code
    }

    /// The one the settings name, or `code-lsp` on the PATH: it is in every
    /// release of Code, beside `code`.
    fn language_server_command(
        &mut self,
        server: &LanguageServerId,
        worktree: &Worktree,
    ) -> Result<zed::Command> {
        let settings = LspSettings::for_worktree(server.as_ref(), worktree)?;
        let binary = settings.binary.as_ref();
        let command = binary
            .and_then(|binary| binary.path.clone())
            .or_else(|| worktree.which("code-lsp"))
            .ok_or("code-lsp is not on the PATH; it is in every release of Code")?;
        Ok(zed::Command {
            command,
            args: binary
                .and_then(|binary| binary.arguments.clone())
                .unwrap_or_default(),
            env: worktree.shell_env(),
        })
    }
}

zed::register_extension!(Code);
