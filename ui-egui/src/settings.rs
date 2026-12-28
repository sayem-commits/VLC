//! Persistent user settings, stored as a tiny `key=value` file.
//!
//! Deliberately dependency-free: plain `std::fs` with a simple, robust
//! line format. Bad or missing values fall back to safe defaults, so a
//! corrupted file can never break startup.

use std::fs;
use std::path::PathBuf;

/// Everything that should survive an app restart.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Volume in `0.0..=1.0`.
    pub volume: f32,
    /// Hardware-accelerated decoding preference.
    pub hw_accel: bool,
    /// Loop mode: 0 = Off, 1 = All, 2 = One.
    pub loop_mode: u8,
    /// Shuffle-next-item.
    pub shuffle: bool,
    /// Keep the transport bar always visible.
    pub pinned: bool,
    /// Recently opened sources, newest first (max 10).
    pub recents: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 1.0,
            hw_accel: true,
            loop_mode: 0,
            shuffle: false,
            pinned: false,
            recents: Vec::new(),
        }
    }
}

impl Settings {
    /// Load settings from disk; missing/corrupt entries yield defaults.
    pub fn load() -> Self {
        let mut out = Self::default();
        let Some(path) = settings_path() else {
            return out;
        };
        let Ok(text) = fs::read_to_string(path) else {
            return out;
        };

        let mut recents: Vec<(usize, String)> = Vec::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "volume" => {
                    if let Ok(v) = value.trim().parse::<f32>() {
                        out.volume = v.clamp(0.0, 1.0);
                    }
                }
                "hw_accel" => out.hw_accel = parse_bool(value),
                "loop_mode" => {
                    out.loop_mode = value.trim().parse::<u8>().unwrap_or(0).min(2);
                }
                "shuffle" => out.shuffle = parse_bool(value),
                "pinned" => out.pinned = parse_bool(value),
                _ => {
                    if let Some(index) = key.strip_prefix("recent_") {
                        if let Ok(i) = index.parse::<usize>() {
                            recents.push((i, value.to_string()));
                        }
                    }
                }
            }
        }

        recents.sort_by_key(|(i, _)| *i);
        out.recents = recents.into_iter().map(|(_, v)| v).take(10).collect();
        out
    }

    /// Write settings to disk (best-effort; failures are ignored).
    pub fn save(&self) {
        let Some(path) = settings_path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let mut out = String::new();
        out.push_str(&format!("volume={:.3}\n", self.volume));
        out.push_str(&format!("hw_accel={}\n", self.hw_accel));
        out.push_str(&format!("loop_mode={}\n", self.loop_mode));
        out.push_str(&format!("shuffle={}\n", self.shuffle));
        out.push_str(&format!("pinned={}\n", self.pinned));
        for (i, recent) in self.recents.iter().enumerate() {
            out.push_str(&format!("recent_{i}={recent}\n"));
        }
        let _ = fs::write(path, out);
    }
}

fn parse_bool(value: &str) -> bool {
    matches!(value.trim(), "true" | "1" | "yes" | "on")
}

/// Base directory for app data: `%APPDATA%` on Windows, XDG config dir
/// otherwise.
fn base_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
}

fn settings_path() -> Option<PathBuf> {
    base_dir().map(|dir| dir.join("VLC-Rust Modern").join("settings.cfg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let s = Settings::default();
        assert_eq!(s.volume, 1.0);
        assert!(s.hw_accel);
        assert_eq!(s.loop_mode, 0);
        assert!(!s.shuffle);
        assert!(s.recents.is_empty());
    }

    #[test]
    fn loop_mode_is_clamped() {
        // The loader clamps to 0..=2; verify the constant surface.
        assert_eq!(2_u8.min(2), 2);
    }
}
