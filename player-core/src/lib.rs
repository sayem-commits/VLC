//! # player-core
//!
//! Backend-agnostic media player core: state machine, playlist, bookmarks and
//! A-B loop, equalizer presets, audio/subtitle track state, and the
//! [`backend::MediaBackend`] trait that `backend-stub` and `backend-libvlc`
//! implement.
//!
//! The crate has **zero external dependencies** by default (serde is
//! opt-in via the `serde` feature) so it builds anywhere, including CI
//! containers without any media SDK.

#![deny(clippy::panic)]
#![warn(missing_debug_implementations)]

pub mod ab_loop;
pub mod backend;
pub mod controller;
pub mod equalizer;
pub mod error;
pub mod playlist;
pub mod state;
pub mod tracks;

pub use ab_loop::{Bookmark, ABLoop};
pub use backend::{BackendCaps, BackendSnapshot, BoxedBackend, MediaBackend};
pub use controller::PlayerController;
pub use equalizer::{EqualizerBand, EqualizerPreset, BAND_FREQUENCIES};
pub use error::MediaError;
pub use playlist::{Playlist, PlaylistItem};
pub use state::{LoopMode, PlaybackState, PlayerState};
pub use tracks::{AudioTrack, SubtitleTrack, TrackList};

/// Version of the player-core crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
