//! Runtime detection of the libvlc shared library and its plugin directory.
//!
//! This module is pure `std` code and compiles on every platform and with or
//! without the `libvlc` feature, so error messages can always explain what is
//! missing and how to fix it. Nothing here panics: missing paths are simply
//! reported in [`RuntimeProbe::diagnostics`].
//!
//! Environment variables honoured:
//!
//! * `VLC_LIBVLC_PATH` — full path to the libvlc shared library file
//!   (e.g. `C:\Program Files\VideoLAN\VLC\libvlc.dll`) **or** a directory
//!   that contains it.
//! * `VLC_PLUGIN_PATH` — directory with VLC plugins (`modules`) when libvlc
//!   cannot find them itself. libvlc also reads this variable directly.
//!
//! The easiest setup on any OS is simply installing the VLC media player.

use std::path::{Path, PathBuf};

/// Result of probing the system for a usable libvlc runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeProbe {
    /// First candidate that exists on disk, if any. Passed to `dlopen` by the
    /// `libvlc` feature; `None` means fall back to bare-name lookup.
    pub lib_path: Option<PathBuf>,
    /// Best guess for the VLC `plugins` directory, for diagnostics only.
    pub plugin_dir_hint: Option<PathBuf>,
    /// Every location that was checked, in order.
    pub searched: Vec<PathBuf>,
    /// Short platform tag for diagnostics, e.g. `"windows"`.
    pub platform: &'static str,
}

impl RuntimeProbe {
    /// Probe the current system for libvlc.
    pub fn probe() -> Self {
        let libs = candidate_libraries();
        let searched = libs.iter().cloned().collect();
        let lib_path = libs.into_iter().find(|p| p.exists());
        let plugin_dirs = candidate_plugin_dirs();
        let plugin_dir_hint = plugin_dirs.into_iter().find(|p| p.exists());
        Self {
            lib_path,
            plugin_dir_hint,
            searched,
            platform: platform_name(),
        }
    }

    /// Multi-line, human-readable diagnostics suitable for error dialogs and
    /// logs. Always mentions at least the generic fix (install VLC).
    pub fn diagnostics(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "libvlc runtime detection (platform: {})\n",
            self.platform
        ));
        match &self.lib_path {
            Some(p) => out.push_str(&format!("  found library : {}\n", p.display())),
            None => out.push_str("  library       : NOT FOUND\n"),
        }
        match &self.plugin_dir_hint {
            Some(p) => out.push_str(&format!("  plugin dir    : {}\n", p.display())),
            None => out.push_str(
                "  plugin dir    : not found (VLC usually resolves this itself)\n",
            ),
        }
        out.push_str("  searched:\n");
        for p in &self.searched {
            out.push_str(&format!("    {}\n", p.display()));
        }
        out.push_str("\nFixes:\n");
        out.push_str("  1. Install the VLC media player (provides libvlc + plugins).\n");
        out.push_str("  2. Or set VLC_LIBVLC_PATH to the full path of libvlc.dll /\n");
        out.push_str("     libvlc.dylib / libvlc.so.5 on your system.\n");
        out.push_str("  3. If plugins fail to load, set VLC_PLUGIN_PATH to the\n");
        out.push_str("     directory that contains VLC's `plugins` folder contents.\n");
        out
    }
}

/// Platform name for diagnostics (`cfg!` is compile-time, so the unused
/// branches are simply constants on each platform — no cross-compilation
/// issues since this module is plain `std`).
pub fn platform_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

/// Candidate absolute paths for the libvlc shared library, in priority order.
/// Bare dlopen names (`libvlc.so.5`, `libvlc.dll`, `libvlc.dylib`) are tried
/// separately by the loader and are therefore not listed here.
pub fn candidate_libraries() -> Vec<PathBuf> {
    let mut out = Vec::new();

    if let Some(env_path) = env_override("VLC_LIBVLC_PATH") {
        if env_path.is_file() {
            out.push(env_path);
        } else if env_path.is_dir() {
            for name in library_file_names() {
                out.push(env_path.join(name));
            }
        }
    }

    if cfg!(windows) {
        for base in [
            r"C:\Program Files\VideoLAN\VLC",
            r"C:\Program Files (x86)\VideoLAN\VLC",
        ] {
            out.push(Path::new(base).join("libvlc.dll"));
        }
    } else if cfg!(target_os = "macos") {
        for base in [
            "/Applications/VLC.app/Contents/MacOS/lib",
            "/usr/local/lib",
            "/opt/homebrew/lib",
            "/opt/local/lib",
        ] {
            out.push(Path::new(base).join("libvlc.dylib"));
        }
    } else if cfg!(target_os = "linux") {
        for base in [
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib64",
            "/usr/lib",
            "/usr/local/lib",
        ] {
            out.push(Path::new(base).join("libvlc.so.5"));
        }
    }

    out
}

/// Candidate directories containing VLC's plugin modules.
pub fn candidate_plugin_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(env_path) = env_override("VLC_PLUGIN_PATH") {
        if env_path.is_dir() {
            out.push(env_path);
        }
    }
    if cfg!(windows) {
        for base in [
            r"C:\Program Files\VideoLAN\VLC\plugins",
            r"C:\Program Files (x86)\VideoLAN\VLC\plugins",
        ] {
            out.push(PathBuf::from(base));
        }
    } else if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/Applications/VLC.app/Contents/MacOS/plugins"));
    } else if cfg!(target_os = "linux") {
        for base in [
            "/usr/lib/x86_64-linux-gnu/vlc/plugins",
            "/usr/lib/aarch64-linux-gnu/vlc/plugins",
            "/usr/lib64/vlc/plugins",
            "/usr/lib/vlc/plugins",
            "/usr/local/lib/vlc/plugins",
        ] {
            out.push(PathBuf::from(base));
        }
    }
    out
}

/// The file names dlopen will try, in order, for the current platform.
pub fn library_file_names() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["libvlc.dll"]
    } else if cfg!(target_os = "macos") {
        vec!["libvlc.dylib", "libvlc.5.dylib"]
    } else {
        vec!["libvlc.so.5", "libvlc.so"]
    }
}

/// Read an environment variable as a `PathBuf` (empty values are ignored).
fn env_override(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_never_panics_and_lists_candidates() {
        let probe = RuntimeProbe::probe();
        assert!(matches!(
            probe.platform,
            "windows" | "macos" | "linux" | "other"
        ));
        // Some candidates must exist in the search list on every platform.
        assert!(!probe.searched.is_empty());
    }

    #[test]
    fn diagnostics_mentions_env_vars() {
        let probe = RuntimeProbe::probe();
        let text = probe.diagnostics();
        assert!(text.contains("VLC_LIBVLC_PATH"));
        assert!(text.contains("VLC_PLUGIN_PATH"));
        assert!(text.contains("libvlc"));
    }

    #[test]
    fn library_names_per_platform() {
        let names = library_file_names();
        assert!(!names.is_empty());
        assert!(names.iter().all(|n| n.starts_with("libvlc")));
    }
}
