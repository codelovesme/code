// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! A path made whole, as `fs::canonicalize` makes it, but in the form a
//! person writes it.
//!
//! On Windows `canonicalize` answers with the extended-length form,
//! `\\?\C:\work\main.code`, which then shows in every error message and
//! fails to compare with the same path spelled plainly. A drive path or a
//! share path that does not need that form is given back without it; one
//! that does (too long, or a name Windows would otherwise refuse) keeps it.

use std::io;
use std::path::{Path, PathBuf};

/// The user's home directory: `$HOME`, or on Windows, where it is seldom
/// set, `%USERPROFILE%`. `~/.code` and `~/.cache/code` are under it.
pub fn home() -> Option<PathBuf> {
    let from = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    from("HOME").or_else(|| {
        if cfg!(windows) {
            from("USERPROFILE")
        } else {
            None
        }
    })
}

/// `fs::canonicalize(path)`, without Windows' `\\?\` where it is not needed.
pub fn canonical(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    std::fs::canonicalize(path).map(plain)
}

#[cfg(not(windows))]
fn plain(path: PathBuf) -> PathBuf {
    path
}

#[cfg(windows)]
fn plain(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    let (rest, unc) = if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        (share, true)
    } else if let Some(drive) = text.strip_prefix(r"\\?\") {
        (drive, false)
    } else {
        return path;
    };
    let drive_path = rest.len() >= 3 && rest.as_bytes()[1] == b':' && rest.as_bytes()[2] == b'\\';
    // What the plain form cannot say: a path past MAX_PATH, or a component
    // Windows reads differently without `\\?\` (a trailing dot or space,
    // a reserved device name).
    let reserved = |name: &str| {
        let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
    };
    let needs_verbatim = rest.len() > 259
        || rest
            .split('\\')
            .any(|c| c.ends_with('.') || c.ends_with(' ') || reserved(c));
    if needs_verbatim || (!unc && !drive_path) {
        return path;
    }
    if unc {
        PathBuf::from(format!(r"\\{rest}"))
    } else {
        PathBuf::from(rest)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::plain;
    use std::path::PathBuf;

    #[test]
    fn a_plain_drive_or_share_path_loses_the_prefix() {
        assert_eq!(
            plain(PathBuf::from(r"\\?\C:\work\main.code")),
            PathBuf::from(r"C:\work\main.code")
        );
        assert_eq!(
            plain(PathBuf::from(r"\\?\UNC\host\share\a")),
            PathBuf::from(r"\\host\share\a")
        );
    }

    #[test]
    fn a_path_that_needs_the_prefix_keeps_it() {
        let dotted = PathBuf::from(r"\\?\C:\work\odd.\main.code");
        assert_eq!(plain(dotted.clone()), dotted);
        let device = PathBuf::from(r"\\?\C:\work\nul\main.code");
        assert_eq!(plain(device.clone()), device);
    }
}
