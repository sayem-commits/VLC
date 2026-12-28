//! The playlist model: ordered media items with metadata, next/prev logic and
//! shuffle-aware ordering, matching VLC-style behaviour.

use std::path::Path;
use std::time::Duration;

/// A single playable item in the playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistItem {
    /// Playlist-stable id.
    pub id: u64,
    /// Source location: file path or URL.
    pub source: String,
    /// Display title (defaults to the file name / URL tail).
    pub title: String,
    /// Known duration, if already probed.
    pub duration: Option<Duration>,
}

impl PlaylistItem {
    /// Create an item from a path or URL. The title is derived from the tail
    /// of the source when no explicit title is given.
    pub fn new(source: impl Into<String>) -> Self {
        let source = source.into();
        let title = default_title(&source);
        Self {
            id: 0,
            source,
            title,
            duration: None,
        }
    }

    /// Attach an explicit display title.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Attach a known duration.
    pub fn with_duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }
}

/// Derive a display title from a path or URL.
pub fn default_title(source: &str) -> String {
    // Strip URL scheme + query for titles like `https://host/file.mp3?x=1`.
    let path_like = if let Some(scheme_end) = source.find("://") {
        let rest = &source[scheme_end + 3..];
        rest.split(['?', '#']).next().unwrap_or(rest)
    } else {
        source.split(['?', '#']).next().unwrap_or(source)
    };
    Path::new(path_like)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| source.to_string())
}

/// An ordered, indexed playlist.
#[derive(Debug, Clone, Default)]
pub struct Playlist {
    items: Vec<PlaylistItem>,
    next_id: u64,
    /// Index of the currently selected item, if any.
    current: Option<usize>,
}

impl Playlist {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an item; returns its assigned id.
    pub fn push(&mut self, item: PlaylistItem) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(PlaylistItem { id, ..item });
        id
    }

    /// Append a source string (convenience around [`Playlist::push`]).
    pub fn push_source(&mut self, source: impl Into<String>) -> u64 {
        self.push(PlaylistItem::new(source))
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the playlist is empty.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// All items, in order.
    pub fn items(&self) -> &[PlaylistItem] {
        &self.items
    }

    /// The currently selected item.
    pub fn current(&self) -> Option<&PlaylistItem> {
        self.current.and_then(|i| self.items.get(i))
    }

    /// Index of the currently selected item.
    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    /// Select an item by index (no bounds panic; out-of-range clears selection).
    pub fn select(&mut self, index: usize) {
        if index < self.items.len() {
            self.current = Some(index);
        } else {
            self.current = None;
        }
    }

    /// Select an item by playlist id.
    pub fn select_by_id(&mut self, id: u64) {
        self.current = self.items.iter().position(|i| i.id == id);
    }

    /// Remove an item by index. Adjusts the current selection sensibly.
    pub fn remove(&mut self, index: usize) -> Option<PlaylistItem> {
        if index >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(index);
        if self.items.is_empty() {
            self.current = None;
        } else if let Some(cur) = self.current {
            match index.cmp(&cur) {
                std::cmp::Ordering::Less => self.current = Some(cur - 1),
                std::cmp::Ordering::Equal => {
                    self.current = Some(cur.min(self.items.len() - 1));
                }
                std::cmp::Ordering::Greater => {}
            }
        }
        Some(removed)
    }

    /// Remove every item and clear the selection.
    pub fn clear(&mut self) {
        self.items.clear();
        self.current = None;
    }

    /// The next index to play. Honors `loop_one` (stay), `loop_all` (wrap) and
    /// `shuffle` (pseudo-random via an internal LCG for determinism in tests).
    /// Returns `None` when the playlist has ended and nothing repeats.
    pub fn next_index(&self, loop_one: bool, loop_all: bool, shuffle: bool) -> Option<usize> {
        let cur = self.current?;
        if loop_one {
            return Some(cur);
        }
        if self.items.is_empty() {
            return None;
        }
        if shuffle {
            // Deterministic pseudo-random step (LCG) so tests are stable.
            let n = self.items.len() as u64;
            let step = (cur as u64 * 6364136223846793005 + 1442695040888963407) % n;
            let next = (cur + step as usize + 1) % self.items.len();
            return Some(next);
        }
        if cur + 1 < self.items.len() {
            Some(cur + 1)
        } else if loop_all {
            Some(0)
        } else {
            None
        }
    }

    /// The previous index; wraps around under `loop_all`, otherwise stops at 0.
    pub fn prev_index(&self, loop_all: bool) -> Option<usize> {
        let cur = self.current?;
        if self.items.is_empty() {
            return None;
        }
        if cur > 0 {
            Some(cur - 1)
        } else if loop_all {
            Some(self.items.len() - 1)
        } else {
            Some(0)
        }
    }

    /// Total duration of all items with known durations.
    pub fn total_known_duration(&self) -> Duration {
        self.items
            .iter()
            .filter_map(|i| i.duration)
            .fold(Duration::ZERO, |acc, d| acc + d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl() -> Playlist {
        let mut p = Playlist::new();
        p.push_source("a.mp3");
        p.push_source("b.mp3");
        p.push_source("c.mkv");
        p.select(0);
        p
    }

    #[test]
    fn titles_derive_from_filenames() {
        let item = PlaylistItem::new("/media/Movies/Great Film (2024).mkv");
        assert_eq!(item.title, "Great Film (2024).mkv");
        let url = PlaylistItem::new("https://example.com/live/stream.m3u8?token=x");
        assert_eq!(url.title, "stream.m3u8");
    }

    #[test]
    fn next_advances_and_stops() {
        let mut p = pl();
        assert_eq!(p.next_index(false, false, false), Some(1));
        p.select(2);
        assert_eq!(p.next_index(false, false, false), None);
    }

    #[test]
    fn loop_all_wraps() {
        let mut p = pl();
        p.select(2);
        assert_eq!(p.next_index(false, true, false), Some(0));
    }

    #[test]
    fn loop_one_stays() {
        let mut p = pl();
        p.select(1);
        assert_eq!(p.next_index(true, false, false), Some(1));
    }

    #[test]
    fn prev_stops_at_start_unless_loop_all() {
        let mut p = pl();
        p.select(0);
        assert_eq!(p.prev_index(false), Some(0));
        assert_eq!(p.prev_index(true), Some(2));
    }

    #[test]
    fn remove_adjusts_selection() {
        let mut p = pl();
        p.select(2);
        p.remove(0);
        assert_eq!(p.current_index(), Some(1));
        assert_eq!(p.items()[1].source, "c.mkv");
    }

    #[test]
    fn ids_are_unique_and_selectable() {
        let mut p = Playlist::new();
        let id1 = p.push_source("x.mp3");
        let id2 = p.push_source("y.mp3");
        assert_ne!(id1, id2);
        p.select_by_id(id2);
        assert_eq!(p.current().map(|i| i.source.as_str()), Some("y.mp3"));
    }
}
