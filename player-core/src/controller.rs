//! The controller: drives a [`crate::backend::MediaBackend`] and keeps a
//! [`PlayerState`] and
//! [`Playlist`] in sync. This is the single object the UI talks to.

use std::time::Duration;

use crate::ab_loop::{make_bookmark, Bookmark};
use crate::backend::BoxedBackend;
use crate::error::MediaError;
use crate::equalizer::EqualizerPreset;
use crate::playlist::{Playlist, PlaylistItem};
use crate::state::{LoopMode, PlaybackState, PlayerState};
use crate::tracks::TrackList;

/// One controller per window/app. Owns the backend (which may be swapped at
/// runtime) and all UI-facing state.
pub struct PlayerController {
    pub state: PlayerState,
    pub playlist: Playlist,
    backend: Option<BoxedBackend>,
    bookmarks: Vec<Bookmark>,
}

impl std::fmt::Debug for PlayerController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayerController")
            .field("state", &self.state)
            .field("playlist_len", &self.playlist.len())
            .field("current_index", &self.playlist.current_index())
            .field("backend", &self.backend_name())
            .field("bookmarks", &self.bookmarks.len())
            .finish()
    }
}

impl Default for PlayerController {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerController {
    /// Create an idle controller with no backend attached yet.
    pub fn new() -> Self {
        Self {
            state: PlayerState::default(),
            playlist: Playlist::new(),
            backend: None,
            bookmarks: Vec::new(),
        }
    }

    /// Attach (or replace) the active backend.
    pub fn set_backend(&mut self, backend: BoxedBackend) {
        if let Some(mut old) = self.backend.take() {
            old.shutdown();
        }
        self.backend = Some(backend);
    }

    /// The name of the active backend, if any.
    pub fn backend_name(&self) -> Option<&str> {
        self.backend.as_ref().map(|b| b.name())
    }

    /// The capability set of the active backend, or all-disabled defaults.
    pub fn backend_caps(&self) -> crate::backend::BackendCaps {
        self.backend
            .as_ref()
            .map(|b| b.caps())
            .unwrap_or_default()
    }

    fn with_backend(
        &mut self,
        f: impl FnOnce(&mut BoxedBackend) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        match self.backend.as_mut() {
            Some(b) => f(b),
            None => Err(MediaError::backend("no backend attached")),
        }
    }

    /// Add a source to the playlist. Does not start playback.
    pub fn enqueue(&mut self, source: impl Into<String>) -> u64 {
        self.playlist.push_source(source)
    }

    /// Add an item to the playlist.
    pub fn enqueue_item(&mut self, item: PlaylistItem) -> u64 {
        self.playlist.push(item)
    }

    /// Load the currently selected playlist item into the backend.
    pub fn load_current(&mut self) -> Result<(), MediaError> {
        let source = self
            .playlist
            .current()
            .map(|i| i.source.clone())
            .ok_or(MediaError::NotLoaded)?;
        self.load_source(&source)
    }

    /// Load an arbitrary source directly and open it in the backend.
    pub fn load_source(&mut self, source: &str) -> Result<(), MediaError> {
        self.state.transition(PlaybackState::Opening)?;
        let result = self.with_backend(|b| b.open(source));
        match result {
            Ok(()) => {
                self.state
                    .reset_for_new_media(crate::playlist::default_title(source), Duration::ZERO);
                self.start_loaded_media()
            }
            Err(e) => {
                self.state.force_state(PlaybackState::Error);
                Err(e)
            }
        }
    }

    /// Select a playlist index and load it.
    pub fn play_index(&mut self, index: usize) -> Result<(), MediaError> {
        self.playlist.select(index);
        let (title, duration) = match self.playlist.current() {
            Some(item) => (item.title.clone(), item.duration.unwrap_or(Duration::ZERO)),
            None => return Err(MediaError::NotLoaded),
        };
        self.load_current_with_meta(title, duration)
    }

    fn load_current_with_meta(
        &mut self,
        title: String,
        duration: Duration,
    ) -> Result<(), MediaError> {
        let source = self
            .playlist
            .current()
            .map(|i| i.source.clone())
            .ok_or(MediaError::NotLoaded)?;
        self.state.transition(PlaybackState::Opening)?;
        let result = self.with_backend(|b| b.open(&source));
        match result {
            Ok(()) => {
                self.state.reset_for_new_media(title, duration);
                self.start_loaded_media()
            }
            Err(e) => {
                self.state.force_state(PlaybackState::Error);
                Err(e)
            }
        }
    }

    /// After a successful `open`: start playback (VLC-style — selecting an
    /// item plays it) and adopt the optimistic Playing state. The periodic
    /// [`Self::tick`] reconciles with real backend facts afterwards.
    fn start_loaded_media(&mut self) -> Result<(), MediaError> {
        self.state.transition(PlaybackState::Playing).ok();
        if self.with_backend(|b| b.play()).is_err() {
            // Some sources (e.g. empty streams) refuse to auto-play; the
            // snapshot poll will keep the UI honest.
            self.state.transition(PlaybackState::Paused).ok();
        }
        Ok(())
    }

    /// Advance to the next playlist entry honoring loop/shuffle modes and
    /// start playing it. Returns `false` when the playlist has ended.
    pub fn play_next(&mut self) -> Result<bool, MediaError> {
        let (loop_one, loop_all, shuffle) = match self.state.loop_mode {
            LoopMode::Off => (false, false, self.state.shuffle),
            LoopMode::All => (false, true, self.state.shuffle),
            LoopMode::One => (true, false, self.state.shuffle),
        };
        match self.playlist.next_index(loop_one, loop_all, shuffle) {
            Some(index) => {
                self.play_index(index)?;
                Ok(true)
            }
            None => {
                self.stop()?;
                Ok(false)
            }
        }
    }

    /// Go to the previous playlist entry and start playing it.
    pub fn play_prev(&mut self) -> Result<bool, MediaError> {
        match self.playlist.prev_index(self.state.loop_mode == LoopMode::All) {
            Some(index) => {
                self.play_index(index)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Begin/resume playback.
    pub fn play(&mut self) -> Result<(), MediaError> {
        self.state.transition(PlaybackState::Playing)?;
        self.with_backend(|b| b.play())
    }

    /// Pause playback.
    pub fn pause(&mut self) -> Result<(), MediaError> {
        self.state.transition(PlaybackState::Paused)?;
        self.with_backend(|b| b.pause())
    }

    /// Toggle between playing and paused.
    pub fn toggle_play(&mut self) -> Result<(), MediaError> {
        match self.state.state {
            PlaybackState::Playing => self.pause(),
            PlaybackState::Paused | PlaybackState::Stopped => self.play(),
            PlaybackState::Idle => match self.play_index(0) {
                Ok(()) => Ok(()),
                Err(_) => Err(MediaError::NotLoaded),
            },
            PlaybackState::Opening => Ok(()),
            PlaybackState::Error => Err(MediaError::State("cannot play after error".into())),
        }
    }

    /// Stop playback.
    pub fn stop(&mut self) -> Result<(), MediaError> {
        self.state.transition(PlaybackState::Stopped)?;
        self.with_backend(|b| b.stop())
    }

    /// Seek to an absolute position.
    pub fn seek(&mut self, position: Duration) -> Result<(), MediaError> {
        self.state.set_position(position);
        self.with_backend(|b| b.seek(position))
    }

    /// Seek relatively by a signed offset (e.g. ±10 s shortcuts).
    pub fn seek_relative(&mut self, delta: i64) -> Result<(), MediaError> {
        let cur = self.state.position.as_secs_f64();
        let target = (cur + delta as f64).max(0.0);
        self.seek(Duration::from_secs_f64(target))
    }

    /// Jump to a normalized progress position in `0.0..=1.0` (scrub bar).
    pub fn seek_fraction(&mut self, fraction: f32) -> Result<(), MediaError> {
        let secs = self.state.duration.as_secs_f32() * fraction.clamp(0.0, 1.0);
        self.seek(Duration::from_secs_f32(secs))
    }

    /// Change playback rate.
    pub fn set_rate(&mut self, rate: f32) -> Result<(), MediaError> {
        self.state.set_rate(rate);
        let rate = self.state.rate;
        self.with_backend(|b| b.set_rate(rate))
    }

    /// Change volume (`0.0..=1.0`).
    pub fn set_volume(&mut self, volume: f32) -> Result<(), MediaError> {
        self.state.set_volume(volume);
        let vol = self.state.volume;
        // Volume is UI-visible even if the backend can't apply it.
        let _ = self.with_backend(|b| b.set_volume(vol));
        Ok(())
    }

    /// Toggle mute.
    pub fn toggle_mute(&mut self) -> Result<(), MediaError> {
        self.state.muted = !self.state.muted;
        let muted = self.state.muted;
        let _ = self.with_backend(|b| b.set_muted(muted));
        Ok(())
    }

    /// Select an audio track by backend id.
    pub fn set_audio_track(&mut self, track_id: Option<u32>) -> Result<(), MediaError> {
        self.state.tracks.selected_audio = track_id;
        self.with_backend(|b| b.set_audio_track(track_id))
    }

    /// Select a subtitle track by backend id (`None` = subtitles off).
    pub fn set_subtitle_track(&mut self, track_id: Option<u32>) -> Result<(), MediaError> {
        self.state.tracks.selected_subtitle = track_id;
        self.with_backend(|b| b.set_subtitle_track(track_id))
    }

    /// Load an external subtitle file.
    pub fn add_subtitle_file(&mut self, path: &str) -> Result<(), MediaError> {
        self.with_backend(|b| b.add_subtitle_file(path))
    }

    /// Apply an equalizer preset (`None` disables it). The selection stays
    /// UI-visible even when the backend cannot apply it (same policy as
    /// volume/mute).
    pub fn set_equalizer(&mut self, preset: Option<&EqualizerPreset>) -> Result<(), MediaError> {
        self.state.set_equalizer(preset);
        let gains = preset.map(|p| {
            let mut g = [0.0_f32; 10];
            for (i, item) in g.iter_mut().enumerate() {
                *item = p.gain_at(i);
            }
            g
        });
        let _ = self.with_backend(|b| b.set_equalizer(gains));
        Ok(())
    }

    /// Set the A-B loop endpoints on the state and push them to the backend.
    pub fn set_ab_loop(
        &mut self,
        a: Option<Duration>,
        b: Option<Duration>,
    ) -> Result<(), MediaError> {
        self.state.ab_loop.a = a;
        self.state.ab_loop.b = b;
        let _ = self.with_backend(|bb| bb.set_ab_loop(a, b));
        Ok(())
    }

    /// Mark the `A` point of the loop at the current position.
    pub fn mark_loop_a(&mut self) -> Result<(), MediaError> {
        let pos = self.state.position;
        self.set_ab_loop(Some(pos), self.state.ab_loop.b)
    }

    /// Mark the `B` point of the loop at the current position.
    pub fn mark_loop_b(&mut self) -> Result<(), MediaError> {
        let pos = self.state.position;
        self.set_ab_loop(self.state.ab_loop.a, Some(pos))
    }

    /// Clear the A-B loop.
    pub fn clear_loop(&mut self) -> Result<(), MediaError> {
        self.set_ab_loop(None, None)
    }

    /// Cycle loop mode: Off -> All -> One -> Off.
    pub fn cycle_loop_mode(&mut self) {
        self.state.loop_mode = match self.state.loop_mode {
            LoopMode::Off => LoopMode::All,
            LoopMode::All => LoopMode::One,
            LoopMode::One => LoopMode::Off,
        };
    }

    /// Toggle shuffle.
    pub fn toggle_shuffle(&mut self) {
        self.state.shuffle = !self.state.shuffle;
    }

    /// Save a bookmark at the current position.
    pub fn add_bookmark(&mut self, label: impl Into<String>) -> u64 {
        let bm = make_bookmark(self.state.position, label);
        self.bookmarks.push(bm.clone());
        bm.id
    }

    /// All saved bookmarks.
    pub fn bookmarks(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    /// Remove a bookmark by id.
    pub fn remove_bookmark(&mut self, id: u64) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b.id != id);
        self.bookmarks.len() != before
    }

    /// Jump to a bookmark by id and resume playback.
    pub fn goto_bookmark(&mut self, id: u64) -> Result<(), MediaError> {
        let pos = self
            .bookmarks
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.position)
            .ok_or(MediaError::NotLoaded)?;
        self.seek(pos)?;
        self.play()
    }

    /// Poll the backend and reconcile UI state. Call this once per frame.
    /// Emulates the A-B loop by seeking when the backend cannot do it itself.
    pub fn tick(&mut self) {
        let snap = match self.backend.as_ref() {
            Some(b) => b.snapshot(),
            None => return,
        };

        if let Some(pos) = snap.position {
            self.state.position = pos;
        }
        if let Some(dur) = snap.duration {
            self.state.duration = dur;
        }
        if let Some(rate) = snap.rate {
            self.state.rate = rate;
        }
        if let Some(vol) = snap.volume {
            self.state.volume = vol.clamp(0.0, 1.0);
        }
        if let Some(tracks) = snap.tracks {
            self.state.tracks = tracks;
        }
        if let Some(playing) = snap.playing {
            // Trust the backend's playing flag, mapping it into our FSM.
            let next = if playing {
                PlaybackState::Playing
            } else if self.state.state == PlaybackState::Playing {
                PlaybackState::Paused
            } else {
                self.state.state
            };
            if next != self.state.state {
                self.state.force_state(next);
            }
        }

        // Emulate the A-B loop when the backend can't.
        if self.state.loop_active() && !self.backend_caps().ab_loop {
            if let Some(b) = self.state.ab_loop.b {
                if self.state.position >= b {
                    if let Some(a) = self.state.ab_loop.a {
                        let _ = self.seek(a);
                    }
                }
            }
        }

        // End of media: advance per loop/shuffle modes, VLC-style. The stub
        // backend reports "paused" at the end, so accept Playing and Paused.
        if !self.state.duration.is_zero()
            && self.state.position >= self.state.duration
            && matches!(
                self.state.state,
                PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Opening
            )
        {
            let _ = self.play_next();
        }
    }

    /// The latest track list as reported by the backend.
    pub fn tracks(&self) -> &TrackList {
        &self.state.tracks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BackendCaps, BackendSnapshot, MediaBackend};
    use std::sync::{Arc, Mutex};

    /// A controllable fake backend used by controller tests.
    #[derive(Default)]
    struct FakeBackend {
        position: Duration,
        duration: Duration,
        playing: bool,
    }

    impl MediaBackend for FakeBackend {
        fn name(&self) -> &str {
            "fake"
        }
        fn caps(&self) -> BackendCaps {
            BackendCaps::default()
        }
        fn open(&mut self, _source: &str) -> Result<(), MediaError> {
            self.duration = Duration::from_secs(100);
            self.position = Duration::ZERO;
            self.playing = true;
            Ok(())
        }
        fn play(&mut self) -> Result<(), MediaError> {
            self.playing = true;
            Ok(())
        }
        fn pause(&mut self) -> Result<(), MediaError> {
            self.playing = false;
            Ok(())
        }
        fn stop(&mut self) -> Result<(), MediaError> {
            self.playing = false;
            self.position = Duration::ZERO;
            Ok(())
        }
        fn seek(&mut self, p: Duration) -> Result<(), MediaError> {
            self.position = p;
            Ok(())
        }
        fn snapshot(&self) -> BackendSnapshot {
            BackendSnapshot {
                position: Some(self.position),
                duration: Some(self.duration),
                playing: Some(self.playing),
                rate: None,
                volume: None,
                tracks: None,
            }
        }
        fn shutdown(&mut self) {
            self.playing = false;
        }
    }

    /// Arc<Mutex<...>> wrapper to let the test observe backend state.
    #[derive(Clone, Default)]
    struct SharedFake {
        inner: Arc<Mutex<FakeBackend>>,
    }

    impl MediaBackend for SharedFake {
        fn name(&self) -> &str {
            "shared-fake"
        }
        fn caps(&self) -> BackendCaps {
            BackendCaps::default()
        }
        fn open(&mut self, source: &str) -> Result<(), MediaError> {
            let mut g = self.inner.lock().unwrap();
            g.open(source)
        }
        fn play(&mut self) -> Result<(), MediaError> {
            self.inner.lock().unwrap().play()
        }
        fn pause(&mut self) -> Result<(), MediaError> {
            self.inner.lock().unwrap().pause()
        }
        fn stop(&mut self) -> Result<(), MediaError> {
            self.inner.lock().unwrap().stop()
        }
        fn seek(&mut self, p: Duration) -> Result<(), MediaError> {
            self.inner.lock().unwrap().seek(p)
        }
        fn snapshot(&self) -> BackendSnapshot {
            self.inner.lock().unwrap().snapshot()
        }
        fn shutdown(&mut self) {
            self.inner.lock().unwrap().shutdown();
        }
    }

    fn controller() -> PlayerController {
        let mut c = PlayerController::new();
        c.set_backend(Box::new(SharedFake::default()));
        c
    }

    #[test]
    fn enqueue_and_play_first() {
        let mut c = controller();
        c.enqueue("a.mp3");
        c.enqueue("b.mp3");
        assert_eq!(c.playlist.len(), 2);
        c.play_index(0).expect("play first");
        assert!(c.state.is_playing());
        assert_eq!(c.state.title, "a.mp3"); // adopted from the playlist item
        assert_eq!(c.backend_name(), Some("shared-fake"));
    }

    #[test]
    fn end_of_media_advances_or_stops() {
        let mut c = controller();
        c.enqueue("only.mp3");
        c.play_index(0).unwrap();
        c.tick(); // adopt duration=100s
        c.seek(Duration::from_secs(100)).unwrap(); // jump to the very end
        c.tick();
        assert_eq!(
            c.state.state,
            PlaybackState::Stopped,
            "playlist should end without looping"
        );
    }

    #[test]
    fn end_of_media_loops_one() {
        let mut c = controller();
        c.state.loop_mode = LoopMode::One;
        c.enqueue("loopme.mp3");
        c.play_index(0).unwrap();
        c.tick();
        c.seek(Duration::from_secs(100)).unwrap();
        c.tick();
        // Replayed the same item: position restarted, still playing.
        assert_eq!(c.playlist.current_index(), Some(0));
        assert_eq!(c.state.position, Duration::ZERO);
        assert!(c.state.is_playing());
    }

    #[test]
    fn pause_resume_and_stop() {
        let mut c = controller();
        c.enqueue("a.mp3");
        c.play_index(0).unwrap();
        c.pause().unwrap();
        assert_eq!(c.state.state, PlaybackState::Paused);
        c.toggle_play().unwrap();
        assert!(c.state.is_playing());
        c.stop().unwrap();
        assert_eq!(c.state.state, PlaybackState::Stopped);
    }

    #[test]
    fn seek_relative_and_fraction() {
        let mut c = controller();
        c.enqueue("a.mp3");
        c.play_index(0).unwrap();
        c.tick(); // adopt duration=100s
        c.seek_relative(30).unwrap();
        assert_eq!(c.state.position, Duration::from_secs(30));
        c.seek_relative(-60).unwrap(); // clamps to 0
        assert_eq!(c.state.position, Duration::ZERO);
        c.seek_fraction(0.5).unwrap();
        assert_eq!(c.state.position, Duration::from_secs(50));
    }

    #[test]
    fn next_without_loop_stops_playlist() {
        let mut c = controller();
        c.enqueue("a.mp3");
        c.play_index(0).unwrap();
        let advanced = c.play_next().unwrap();
        assert!(!advanced);
        assert_eq!(c.state.state, PlaybackState::Stopped);
    }

    #[test]
    fn next_with_loop_all_wraps() {
        let mut c = controller();
        c.state.loop_mode = LoopMode::All;
        c.enqueue("a.mp3");
        c.enqueue("b.mp3");
        c.play_index(0).unwrap();
        assert!(c.play_next().unwrap());
        assert_eq!(c.playlist.current_index(), Some(1));
        assert!(c.play_next().unwrap());
        assert_eq!(c.playlist.current_index(), Some(0));
    }

    #[test]
    fn bookmarks_round_trip() {
        let mut c = controller();
        c.enqueue("a.mp3");
        c.play_index(0).unwrap();
        c.tick();
        c.seek(Duration::from_secs(42)).unwrap();
        let id = c.add_bookmark("chapter 2");
        assert_eq!(c.bookmarks().len(), 1);
        c.seek(Duration::ZERO).unwrap();
        c.goto_bookmark(id).unwrap();
        assert_eq!(c.state.position, Duration::from_secs(42));
        assert!(c.remove_bookmark(id));
        assert!(c.bookmarks().is_empty());
    }

    #[test]
    fn ab_loop_emulated_by_tick() {
        let mut c = controller();
        c.enqueue("a.mp3");
        c.play_index(0).unwrap();
        c.tick();
        c.mark_loop_a().unwrap(); // at 0
        c.seek(Duration::from_secs(10)).unwrap();
        c.mark_loop_b().unwrap(); // at 10
        assert!(c.state.loop_active());
        // Jump past B; tick should snap us back to A.
        c.seek(Duration::from_secs(30)).unwrap();
        c.tick();
        assert!(c.state.position < Duration::from_secs(11));
    }

    #[test]
    fn equalizer_preset_applies() {
        let mut c = controller();
        let rock = EqualizerPreset::all()
            .into_iter()
            .find(|p| p.name == "Rock")
            .unwrap();
        c.set_equalizer(Some(&rock)).unwrap();
        assert_eq!(c.state.equalizer.as_deref(), Some("Rock"));
        c.set_equalizer(None).unwrap();
        assert_eq!(c.state.equalizer, None);
    }

    #[test]
    fn cycle_loop_and_shuffle() {
        let mut c = controller();
        c.cycle_loop_mode();
        assert_eq!(c.state.loop_mode, LoopMode::All);
        c.cycle_loop_mode();
        assert_eq!(c.state.loop_mode, LoopMode::One);
        c.cycle_loop_mode();
        assert_eq!(c.state.loop_mode, LoopMode::Off);
        c.toggle_shuffle();
        assert!(c.state.shuffle);
    }
}
