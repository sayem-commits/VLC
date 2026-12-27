//! The media player state machine.
//!
//! [`PlaybackState`] models the finite set of playback states and the legal
//! transitions between them. [`PlayerState`] bundles everything the UI needs:
//! playback state, position/duration, rate, volume, mute, loop mode, A-B loop,
//! equalizer selection, and track lists.

use std::time::Duration;

use crate::ab_loop::ABLoop;
use crate::error::MediaError;
use crate::equalizer::EqualizerPreset;
use crate::tracks::TrackList;

/// Finite playback states with legal transition rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaybackState {
    /// Nothing loaded yet, or the current item finished without looping.
    Idle,
    /// Media is loading / buffering.
    Opening,
    /// Actively playing.
    Playing,
    /// Paused at the current position.
    Paused,
    /// Stopped (position reset to zero, media still attached).
    Stopped,
    /// The current item failed to play or ended with an error.
    Error,
}

impl PlaybackState {
    /// A short, human-readable name (used by tests, logs and the UI).
    pub fn as_str(&self) -> &'static str {
        match self {
            PlaybackState::Idle => "idle",
            PlaybackState::Opening => "opening",
            PlaybackState::Playing => "playing",
            PlaybackState::Paused => "paused",
            PlaybackState::Stopped => "stopped",
            PlaybackState::Error => "error",
        }
    }

    /// Whether the state machine permits a direct transition `self -> next`.
    pub fn can_transition_to(&self, next: PlaybackState) -> bool {
        use PlaybackState::*;
        matches!(
            (self, next),
            // From Idle/Opening/Playing/Paused/Stopped/Error we may always try
            // to open new media or report a new error.
            (_, Opening) | (_, Error)
                // Anything can settle into idle (e.g. playlist drained).
                | (_, Idle)
                // Playing may pause or stop.
                | (Playing, Paused)
                | (Playing, Stopped)
                // Paused may resume or stop.
                | (Paused, Playing)
                | (Paused, Stopped)
                // Stopped may start playing again (restart / next item).
                | (Stopped, Playing)
                // Opening resolves into playing, paused (rare) or stopped.
                | (Opening, Playing)
                | (Opening, Paused)
                | (Opening, Stopped)
                // A paused stream can drop to idle when the item is unloaded.
                | (Paused, Idle)
        )
    }
}

impl std::fmt::Display for PlaybackState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How the playlist repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopMode {
    /// Play the playlist through once.
    #[default]
    Off,
    /// Repeat the whole playlist.
    All,
    /// Repeat the current item.
    One,
}

/// Aggregate player state owned by the UI-facing controller.
#[derive(Debug, Clone)]
pub struct PlayerState {
    /// Current finite state.
    pub state: PlaybackState,
    /// Elapsed position in the current media (zero when unknown).
    pub position: Duration,
    /// Total duration of the current media (zero when unknown / live).
    pub duration: Duration,
    /// Playback rate multiplier (1.0 = normal).
    pub rate: f32,
    /// Volume in the range 0.0..=1.0.
    pub volume: f32,
    /// Whether audio output is muted.
    pub muted: bool,
    /// Playlist repeat behaviour.
    pub loop_mode: LoopMode,
    /// Shuffle-next-item behaviour.
    pub shuffle: bool,
    /// A-B repeat region.
    pub ab_loop: ABLoop,
    /// Name of the active equalizer preset (`None` = disabled).
    pub equalizer: Option<String>,
    /// Audio/subtitle tracks as reported by the backend.
    pub tracks: TrackList,
    /// Short caption of the current media (file name or stream title).
    pub title: String,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            state: PlaybackState::Idle,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            rate: 1.0,
            volume: 1.0,
            muted: false,
            loop_mode: LoopMode::Off,
            shuffle: false,
            ab_loop: ABLoop::new(),
            equalizer: None,
            tracks: TrackList::default(),
            title: String::new(),
        }
    }
}

impl PlayerState {
    /// Transition to `next` if legal, otherwise return [`MediaError::State`].
    pub fn transition(&mut self, next: PlaybackState) -> Result<(), MediaError> {
        if self.state == next {
            return Ok(()); // Idempotent self-transitions are fine.
        }
        if !self.state.can_transition_to(next) {
            return Err(MediaError::State(format!(
                "illegal transition {} -> {}",
                self.state, next
            )));
        }
        self.state = next;
        Ok(())
    }

    /// Force the state (bypasses transition rules; for backend-driven events
    /// that may arrive out of band, e.g. `Error` while `Opening`).
    pub fn force_state(&mut self, next: PlaybackState) {
        self.state = next;
    }

    /// Whether the transport should currently be advancing.
    pub fn is_playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    /// Normalized progress in `0.0..=1.0`; `0.0` when the duration is unknown.
    pub fn progress(&self) -> f32 {
        if self.duration.is_zero() {
            0.0
        } else {
            let secs = self.position.as_secs_f32() / self.duration.as_secs_f32();
            secs.clamp(0.0, 1.0)
        }
    }

    /// Seek to an absolute position, clamped to `[0, duration]` when known.
    pub fn set_position(&mut self, pos: Duration) {
        let max = if self.duration.is_zero() {
            pos
        } else {
            self.duration
        };
        self.position = pos.min(max);
    }

    /// Set the playback rate, clamped to VLC's `0.25..=4.0` range.
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.clamp(0.25, 4.0);
    }

    /// Set the volume, clamped to `0.0..=1.0`.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if self.volume > 0.0 {
            self.muted = false;
        }
    }

    /// Apply an equalizer preset by name (`None` disables the equalizer).
    pub fn set_equalizer(&mut self, preset: Option<&EqualizerPreset>) {
        self.equalizer = preset.map(|p| p.name.clone());
    }

    /// Reset per-media transient state (position, tracks, A-B loop) when a new
    /// item is loaded.
    pub fn reset_for_new_media(&mut self, title: impl Into<String>, duration: Duration) {
        self.title = title.into();
        self.position = Duration::ZERO;
        self.duration = duration;
        self.ab_loop.clear();
        self.tracks = TrackList::default();
    }

    /// Whether the A-B loop is currently active and should be enforced.
    pub fn loop_active(&self) -> bool {
        self.ab_loop.active()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ab_loop::ABLoop;
    use std::time::Duration;

    #[test]
    fn legal_transitions() {
        let mut s = PlayerState::default();
        assert!(s.transition(PlaybackState::Opening).is_ok());
        assert!(s.transition(PlaybackState::Playing).is_ok());
        assert!(s.transition(PlaybackState::Paused).is_ok());
        assert!(s.transition(PlaybackState::Playing).is_ok());
        assert!(s.transition(PlaybackState::Stopped).is_ok());
        assert!(s.transition(PlaybackState::Playing).is_ok());
        assert!(s.transition(PlaybackState::Idle).is_ok());
    }

    #[test]
    fn illegal_transition_rejected() {
        let mut s = PlayerState::default();
        // Idle -> Playing directly is not a legal transition; must open first.
        assert!(s.transition(PlaybackState::Playing).is_err());
        assert_eq!(s.state, PlaybackState::Idle);
    }

    #[test]
    fn progress_is_clamped() {
        let mut s = PlayerState::default();
        s.duration = Duration::from_secs(100);
        s.position = Duration::from_secs(250);
        assert!((s.progress() - 1.0).abs() < f32::EPSILON);
        s.position = Duration::from_secs(50);
        assert!((s.progress() - 0.5).abs() < 0.01);
    }

    #[test]
    fn rate_and_volume_clamped() {
        let mut s = PlayerState::default();
        s.set_rate(10.0);
        assert_eq!(s.rate, 4.0);
        s.set_rate(0.0);
        assert_eq!(s.rate, 0.25);
        s.set_volume(2.0);
        assert_eq!(s.volume, 1.0);
    }

    #[test]
    fn volume_zero_does_not_unmute() {
        let mut s = PlayerState::default();
        s.muted = true;
        s.set_volume(0.0);
        assert!(s.muted);
        s.set_volume(0.5);
        assert!(!s.muted);
    }

    #[test]
    fn reset_for_new_media_clears_transient() {
        let mut s = PlayerState::default();
        s.duration = Duration::from_secs(10);
        s.position = Duration::from_secs(5);
        s.ab_loop = ABLoop::new();
        s.ab_loop.set_a(Duration::from_secs(1));
        s.ab_loop.set_b(Duration::from_secs(2));
        s.reset_for_new_media("movie.mkv", Duration::from_secs(600));
        assert_eq!(s.title, "movie.mkv");
        assert_eq!(s.position, Duration::ZERO);
        assert_eq!(s.duration, Duration::from_secs(600));
        assert!(!s.loop_active());
    }
}
