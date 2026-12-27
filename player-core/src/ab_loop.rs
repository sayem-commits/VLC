//! Bookmarks and A-B loop state.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static BOOKMARK_ID: AtomicU64 = AtomicU64::new(1);

fn next_bookmark_id() -> u64 {
    BOOKMARK_ID.fetch_add(1, Ordering::Relaxed)
}

/// A saved position in the media with an optional label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub id: u64,
    pub position: Duration,
    pub label: String,
}

/// An A-B repeat region. Both endpoints are optional; the loop is only active
/// once both `a` and `b` are set and `a < b`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ABLoop {
    pub a: Option<Duration>,
    pub b: Option<Duration>,
}

impl ABLoop {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.a = None;
        self.b = None;
    }

    /// Set the `A` endpoint. If `pos` is at or after `b`, `b` is cleared so the
    /// region stays valid (`a < b`).
    pub fn set_a(&mut self, pos: Duration) {
        if let Some(b) = self.b {
            if pos >= b {
                self.b = None;
            }
        }
        self.a = Some(pos);
    }

    /// Set the `B` endpoint. Ignored if it would make `b <= a`.
    pub fn set_b(&mut self, pos: Duration) {
        if let Some(a) = self.a {
            if pos <= a {
                return;
            }
        }
        self.b = Some(pos);
    }

    /// `true` only when both endpoints exist and `a < b`.
    pub fn active(&self) -> bool {
        match (self.a, self.b) {
            (Some(a), Some(b)) => a < b,
            _ => false,
        }
    }
}

/// Create a new bookmark at `position` with `label`.
pub fn make_bookmark(position: Duration, label: impl Into<String>) -> Bookmark {
    Bookmark {
        id: next_bookmark_id(),
        position,
        label: label.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_requires_both_endpoints() {
        let mut l = ABLoop::new();
        assert!(!l.active());
        l.set_a(Duration::from_secs(10));
        assert!(!l.active());
        l.set_b(Duration::from_secs(30));
        assert!(l.active());
    }

    #[test]
    fn loop_rejects_out_of_order() {
        let mut l = ABLoop::new();
        l.set_a(Duration::from_secs(30));
        l.set_b(Duration::from_secs(10)); // ignored
        assert!(!l.active());
        assert_eq!(l.b, None);
    }

    #[test]
    fn setting_a_after_b_clears_b() {
        let mut l = ABLoop::new();
        l.set_a(Duration::from_secs(5));
        l.set_b(Duration::from_secs(20));
        l.set_a(Duration::from_secs(25)); // clears b since >= b
        assert_eq!(l.b, None);
        assert!(!l.active());
    }

    #[test]
    fn bookmark_ids_are_unique() {
        let a = make_bookmark(Duration::ZERO, "a");
        let b = make_bookmark(Duration::ZERO, "b");
        assert_ne!(a.id, b.id);
    }
}
