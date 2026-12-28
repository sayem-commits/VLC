//! # backend-stub
//!
//! A fully in-process, dependency-free [`MediaBackend`] implementation. It
//! simulates a media file with a configurable duration, advances playback on
//! the wall clock while "playing", and supports seeking, rate, volume, fake
//! audio/subtitle tracks, the equalizer, A-B loop enforcement and external
//! subtitle loading.
//!
//! This backend lets `cargo check --workspace` and `cargo test` succeed on
//! machines with **no VLC SDK / native codecs installed** — including CI — and
//! doubles as a demo source so the UI can be developed against a live
//! "playing" clock.
//!
//! ```no_run
//! use backend_stub::StubBackend;
//! use player_core::{BoxedBackend, MediaBackend};
//!
//! let mut backend: BoxedBackend = Box::new(StubBackend::new());
//! backend.open("demo.mp4").expect("stub always opens");
//! backend.play().expect("stub always plays");
//! ```

#![deny(clippy::panic)]
#![warn(missing_debug_implementations)]

use std::time::{Duration, Instant};

use player_core::backend::{BackendCaps, BackendSnapshot, MediaBackend};
use player_core::error::MediaError;
use player_core::tracks::{AudioTrack, SubtitleTrack, TrackList};

/// Default simulated media duration (2 minutes).
const DEFAULT_SIMULATED_DURATION: Duration = Duration::from_secs(120);

/// In-process simulated playback backend.
#[derive(Debug)]
pub struct StubBackend {
    media: Option<StubMedia>,
    caps: BackendCaps,
    volume: f32,
    muted: bool,
    rate: f32,
    equalizer: Option<[f32; 10]>,
    ab_loop: (Option<Duration>, Option<Duration>),
    /// Wall-clock instant the current "play" segment started.
    resume_at: Option<Instant>,
    /// Position captured when the current "play" segment started / paused.
    resume_position: Duration,
    tracks: TrackList,
    simulated_duration: Duration,
    fail_open: bool,
}

/// The currently "loaded" simulated media.
#[derive(Debug)]
struct StubMedia {
    duration: Duration,
}

impl Default for StubBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl StubBackend {
    /// Create a stub with default caps and 100 % volume.
    pub fn new() -> Self {
        Self {
            media: None,
            caps: BackendCaps {
                video: true,
                seek: true,
                rate: true,
                volume: true,
                equalizer: true,
                ab_loop: true,
                external_subtitles: true,
            },
            volume: 1.0,
            muted: false,
            rate: 1.0,
            equalizer: None,
            ab_loop: (None, None),
            resume_at: None,
            resume_position: Duration::ZERO,
            tracks: TrackList::default(),
            simulated_duration: DEFAULT_SIMULATED_DURATION,
            fail_open: false,
        }
    }

    /// Configure the simulated duration for the *next* opened media.
    pub fn with_duration(mut self, duration: Duration) -> Self {
        self.simulated_duration = duration;
        self
    }

    /// Make `open` fail (used by tests to exercise error paths).
    pub fn failing() -> Self {
        let mut s = Self::new();
        s.fail_open = true;
        s
    }

    /// Current computed position, integrating the wall clock while playing.
    fn computed_position(&self) -> Duration {
        let base = self.resume_position;
        match (self.media.as_ref(), self.resume_at) {
            (Some(media), Some(started)) => {
                let elapsed = started.elapsed().as_secs_f64() * self.rate as f64;
                (base + Duration::from_secs_f64(elapsed)).min(media.duration)
            }
            _ => base,
        }
    }

    /// Populate a plausible fake track list for the newly opened media.
    fn populate_tracks(&mut self) {
        self.tracks = TrackList {
            audio: vec![
                AudioTrack {
                    id: 1,
                    name: "Track 1 - Stereo".into(),
                    language: Some("en".into()),
                    selected: true,
                },
                AudioTrack {
                    id: 2,
                    name: "Director commentary".into(),
                    language: Some("en".into()),
                    selected: false,
                },
            ],
            subtitle: vec![SubtitleTrack {
                id: 3,
                name: "English (embedded)".into(),
                language: Some("en".into()),
                selected: false,
            }],
            selected_audio: Some(1),
            selected_subtitle: None,
        };
    }

    /// Whether playback has reached the (known, non-zero) end of the media.
    fn at_end(&self, pos: Duration) -> bool {
        match self.media.as_ref() {
            Some(m) => m.duration > Duration::ZERO && pos >= m.duration,
            None => false,
        }
    }

    /// The simulated duration that the next `open` will use.
    pub fn simulated_duration(&self) -> Duration {
        self.simulated_duration
    }

    /// Gains of the equalizer currently applied, if any.
    pub fn applied_equalizer(&self) -> Option<[f32; 10]> {
        self.equalizer
    }

    /// Whether audio output is currently muted.
    pub fn is_muted(&self) -> bool {
        self.muted
    }
}

impl MediaBackend for StubBackend {
    fn name(&self) -> &str {
        "stub"
    }

    fn caps(&self) -> BackendCaps {
        self.caps
    }

    fn open(&mut self, _source: &str) -> Result<(), MediaError> {
        if self.fail_open {
            return Err(MediaError::load("stub configured to fail"));
        }
        self.media = Some(StubMedia {
            duration: self.simulated_duration,
        });
        self.resume_position = Duration::ZERO;
        self.resume_at = None;
        self.ab_loop = (None, None);
        self.populate_tracks();
        Ok(())
    }

    fn play(&mut self) -> Result<(), MediaError> {
        if self.media.is_none() {
            return Err(MediaError::NotLoaded);
        }
        if self.resume_at.is_none() {
            self.resume_at = Some(Instant::now());
        }
        Ok(())
    }

    fn pause(&mut self) -> Result<(), MediaError> {
        self.resume_position = self.computed_position();
        self.resume_at = None;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), MediaError> {
        self.resume_position = Duration::ZERO;
        self.resume_at = None;
        Ok(())
    }

    fn seek(&mut self, position: Duration) -> Result<(), MediaError> {
        if self.media.is_none() {
            return Err(MediaError::NotLoaded);
        }
        let max = self
            .media
            .as_ref()
            .map(|m| m.duration)
            .unwrap_or(position);
        self.resume_position = position.min(max);
        // If we were playing, keep playing from the new position.
        self.resume_at = self.resume_at.map(|_| Instant::now());
        Ok(())
    }

    fn set_rate(&mut self, rate: f32) -> Result<(), MediaError> {
        // Freeze accumulated time at the old rate, then re-arm at the new one.
        self.resume_position = self.computed_position();
        self.resume_at = self.resume_at.map(|_| Instant::now());
        self.rate = rate.clamp(0.25, 4.0);
        Ok(())
    }

    fn set_volume(&mut self, volume: f32) -> Result<(), MediaError> {
        self.volume = volume.clamp(0.0, 1.0);
        if self.volume > 0.0 {
            self.muted = false;
        }
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), MediaError> {
        self.muted = muted;
        Ok(())
    }

    fn set_audio_track(&mut self, track_id: Option<u32>) -> Result<(), MediaError> {
        if self.media.is_none() {
            return Err(MediaError::NotLoaded);
        }
        for t in &mut self.tracks.audio {
            t.selected = Some(t.id) == track_id;
        }
        self.tracks.selected_audio = track_id;
        Ok(())
    }

    fn set_subtitle_track(&mut self, track_id: Option<u32>) -> Result<(), MediaError> {
        if self.media.is_none() {
            return Err(MediaError::NotLoaded);
        }
        for t in &mut self.tracks.subtitle {
            t.selected = Some(t.id) == track_id;
        }
        self.tracks.selected_subtitle = track_id;
        Ok(())
    }

    fn add_subtitle_file(&mut self, path: &str) -> Result<(), MediaError> {
        if self.media.is_none() {
            return Err(MediaError::NotLoaded);
        }
        // External subtitles get ids from 101 upward so they can never
        // collide with embedded track ids (first one is 101, since the
        // embedded list already contributes to `len`).
        let next_id = 100 + self.tracks.subtitle.len() as u32;
        let name = player_core::playlist::default_title(path);
        self.tracks.subtitle.push(SubtitleTrack {
            id: next_id,
            name,
            language: None,
            selected: false,
        });
        self.tracks.selected_subtitle = Some(next_id);
        for t in &mut self.tracks.subtitle {
            t.selected = Some(t.id) == self.tracks.selected_subtitle;
        }
        Ok(())
    }

    fn set_equalizer(&mut self, gains: Option<[f32; 10]>) -> Result<(), MediaError> {
        self.equalizer = gains;
        Ok(())
    }

    fn set_ab_loop(&mut self, a: Option<Duration>, b: Option<Duration>) -> Result<(), MediaError> {
        self.ab_loop = (a, b);
        Ok(())
    }

    fn snapshot(&self) -> BackendSnapshot {
        let mut pos = self.computed_position();
        // Enforce the A-B loop exactly like a real backend would: when the
        // position reaches B, report it back at A.
        if let (Some(a), Some(b)) = self.ab_loop {
            if a < b && pos >= b {
                pos = a;
            }
        }
        let playing = self.resume_at.is_some() && !self.at_end(pos);
        BackendSnapshot {
            position: self.media.as_ref().map(|_| pos),
            duration: self.media.as_ref().map(|m| m.duration),
            playing: self.media.as_ref().map(|_| playing),
            rate: Some(self.rate),
            volume: Some(self.volume),
            tracks: self.media.as_ref().map(|_| self.tracks.clone()),
        }
    }

    fn shutdown(&mut self) {
        self.media = None;
        self.resume_at = None;
        self.resume_position = Duration::ZERO;
        self.tracks = TrackList::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;

    fn backend() -> StubBackend {
        StubBackend::new().with_duration(Duration::from_secs(60))
    }

    #[test]
    fn open_play_and_position_advances() {
        let mut b = backend();
        assert_eq!(b.name(), "stub");
        b.open("movie.mkv").expect("open");
        let snap = b.snapshot();
        assert_eq!(snap.playing, Some(false)); // loaded but not playing yet
        b.play().expect("play");
        sleep(Duration::from_millis(30));
        let snap = b.snapshot();
        assert_eq!(snap.playing, Some(true));
        let pos = snap.position.expect("position");
        assert!(pos > Duration::ZERO, "position should have advanced");
        assert_eq!(snap.duration, Some(Duration::from_secs(60)));
    }

    #[test]
    fn pause_freezes_position() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.play().unwrap();
        sleep(Duration::from_millis(20));
        b.pause().unwrap();
        let p1 = b.snapshot().position.unwrap();
        sleep(Duration::from_millis(20));
        let p2 = b.snapshot().position.unwrap();
        assert_eq!(p1, p2, "position must freeze while paused");
    }

    #[test]
    fn seek_clamps_to_duration() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.seek(Duration::from_secs(500)).unwrap();
        assert_eq!(
            b.snapshot().position,
            Some(Duration::from_secs(60)),
            "seek must clamp to duration"
        );
        b.seek(Duration::from_secs(30)).unwrap();
        assert_eq!(b.snapshot().position, Some(Duration::from_secs(30)));
    }

    #[test]
    fn open_without_media_fails_play() {
        let mut b = backend();
        assert_eq!(b.play(), Err(MediaError::NotLoaded));
        assert_eq!(b.seek(Duration::ZERO), Err(MediaError::NotLoaded));
        assert_eq!(b.snapshot().position, None);
    }

    #[test]
    fn failing_backend_reports_error() {
        let mut b = StubBackend::failing();
        let err = b.open("x.mp4").unwrap_err();
        assert!(matches!(err, MediaError::LoadFailed(_)));
    }

    #[test]
    fn rate_changes_advance_faster() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.play().unwrap();
        b.set_rate(4.0).unwrap();
        sleep(Duration::from_millis(40));
        let pos = b.snapshot().position.unwrap();
        // 40 ms at 4x => ~160 ms of media time. Use a generous lower bound.
        assert!(
            pos >= Duration::from_millis(100),
            "4x rate should advance quickly, got {pos:?}"
        );
    }

    #[test]
    fn ab_loop_snaps_back_to_a() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.seek(Duration::from_secs(10)).unwrap();
        b.set_ab_loop(Some(Duration::from_secs(10)), Some(Duration::from_secs(20)))
            .unwrap();
        b.seek(Duration::from_secs(45)).unwrap();
        b.play().unwrap();
        let snap = b.snapshot();
        assert_eq!(snap.position, Some(Duration::from_secs(10)));
    }

    #[test]
    fn tracks_are_reported_and_selectable() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        let snap = b.snapshot();
        let tracks = snap.tracks.expect("tracks");
        assert_eq!(tracks.audio.len(), 2);
        assert_eq!(tracks.selected_audio, Some(1));

        b.set_audio_track(Some(2)).unwrap();
        let tracks = b.snapshot().tracks.expect("tracks");
        assert_eq!(tracks.selected_audio, Some(2));
        assert!(tracks.audio_by_id(2).expect("exists").selected);
        assert!(!tracks.audio_by_id(1).expect("exists").selected);

        b.set_subtitle_track(Some(3)).unwrap();
        let tracks = b.snapshot().tracks.expect("tracks");
        assert_eq!(tracks.selected_subtitle, Some(3));
    }

    #[test]
    fn external_subtitle_adds_track() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.add_subtitle_file("/media/movie.forced.srt").unwrap();
        let tracks = b.snapshot().tracks.expect("tracks");
        assert_eq!(tracks.subtitle.len(), 2);
        assert_eq!(tracks.selected_subtitle, Some(101));
        let added = tracks.subtitle_by_id(101).expect("added");
        assert_eq!(added.name, "movie.forced.srt");
    }

    #[test]
    fn volume_and_mute() {
        let mut b = backend();
        b.set_volume(0.5).unwrap();
        assert_eq!(b.snapshot().volume, Some(0.5));
        b.set_muted(true).unwrap();
        assert!(b.is_muted());
        b.set_volume(0.8).unwrap(); // unmuting volume clears mute
        assert!(!b.is_muted());
    }

    #[test]
    fn equalizer_applied() {
        let mut b = backend();
        let gains = [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0];
        b.set_equalizer(Some(gains)).unwrap();
        assert_eq!(b.applied_equalizer(), Some(gains));
        b.set_equalizer(None).unwrap();
        assert_eq!(b.applied_equalizer(), None);
    }

    #[test]
    fn stop_resets_position() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.play().unwrap();
        sleep(Duration::from_millis(20));
        b.stop().unwrap();
        assert_eq!(b.snapshot().position, Some(Duration::ZERO));
    }

    #[test]
    fn shutdown_releases_media() {
        let mut b = backend();
        b.open("movie.mkv").unwrap();
        b.shutdown();
        assert_eq!(b.snapshot().position, None);
        assert_eq!(b.play(), Err(MediaError::NotLoaded));
    }

    #[test]
    fn backend_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<StubBackend>();
        assert_send::<player_core::BoxedBackend>();
    }
}
