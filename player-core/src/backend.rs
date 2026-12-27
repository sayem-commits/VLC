//! The backend abstraction.
//!
//! [`MediaBackend`] is the single trait every playback backend implements.
//! It is object-safe (`dyn`-compatible) and every method has a real default
//! implementation, so minimal backends only override what they can support —
//! there are no `todo!()`s and no mandatory unsafe code.

use std::time::Duration;

use crate::error::MediaError;
use crate::tracks::TrackList;

/// Capabilities a backend declares so the UI can adapt without probing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendCaps {
    /// Can render video (false = audio-only backends).
    pub video: bool,
    /// Supports seeking within the stream.
    pub seek: bool,
    /// Supports playback-rate changes.
    pub rate: bool,
    /// Supports volume / mute control.
    pub volume: bool,
    /// Supports audio equalizer control.
    pub equalizer: bool,
    /// Supports A-B loop enforcement inside the backend (the controller can
    /// always emulate it by seeking, so this is an optimization hint).
    pub ab_loop: bool,
    /// Supports external subtitle files loaded at runtime.
    pub external_subtitles: bool,
}

impl Default for BackendCaps {
    fn default() -> Self {
        Self {
            video: true,
            seek: true,
            rate: true,
            volume: true,
            equalizer: false,
            ab_loop: false,
            external_subtitles: true,
        }
    }
}

/// A snapshot of backend-reported playback facts (position, duration, tracks).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackendSnapshot {
    pub position: Option<Duration>,
    pub duration: Option<Duration>,
    pub playing: Option<bool>,
    pub rate: Option<f32>,
    pub volume: Option<f32>,
    pub tracks: Option<TrackList>,
}

/// The playback backend interface.
///
/// Implementations must be usable from the UI thread; internal threading is
/// their own concern. All methods are non-panicking: problems are reported as
/// [`MediaError`] or silently capped/ignored.
pub trait MediaBackend {
    /// Human-readable backend name, e.g. `"libvlc"`, `"stub"`.
    fn name(&self) -> &str;

    /// What this backend supports.
    fn caps(&self) -> BackendCaps;

    /// Start playing `source` (path or URL). Replaces any current media.
    fn open(&mut self, source: &str) -> Result<(), MediaError>;

    /// Begin playback of the opened media.
    fn play(&mut self) -> Result<(), MediaError>;

    /// Pause playback (keeps position).
    fn pause(&mut self) -> Result<(), MediaError>;

    /// Stop playback and reset the position.
    fn stop(&mut self) -> Result<(), MediaError>;

    /// Seek to an absolute position. Backends that cannot seek return
    /// [`MediaError::Unsupported`].
    fn seek(&mut self, _position: Duration) -> Result<(), MediaError> {
        Err(MediaError::unsupported("seek"))
    }

    /// Set the playback rate (`1.0` = normal).
    fn set_rate(&mut self, _rate: f32) -> Result<(), MediaError> {
        Err(MediaError::unsupported("playback rate"))
    }

    /// Set the volume in `0.0..=1.0`.
    fn set_volume(&mut self, _volume: f32) -> Result<(), MediaError> {
        Err(MediaError::unsupported("volume"))
    }

    /// Mute or unmute audio output.
    fn set_muted(&mut self, _muted: bool) -> Result<(), MediaError> {
        Err(MediaError::unsupported("mute"))
    }

    /// Select an audio track by backend track id (`None` = default).
    fn set_audio_track(&mut self, _track_id: Option<u32>) -> Result<(), MediaError> {
        Err(MediaError::unsupported("audio track selection"))
    }

    /// Select a subtitle track by backend track id (`None` = off).
    fn set_subtitle_track(&mut self, _track_id: Option<u32>) -> Result<(), MediaError> {
        Err(MediaError::unsupported("subtitle track selection"))
    }

    /// Load an external subtitle file for the current media.
    fn add_subtitle_file(&mut self, _path: &str) -> Result<(), MediaError> {
        Err(MediaError::unsupported("external subtitles"))
    }

    /// Apply a 10-band equalizer: gains are dB values for the standard band
    /// frequencies (31 Hz .. 16 kHz). `None` disables the equalizer.
    fn set_equalizer(&mut self, _gains: Option<[f32; 10]>) -> Result<(), MediaError> {
        Err(MediaError::unsupported("equalizer"))
    }

    /// Configure an A-B repeat region inside the backend (`None` clears it).
    /// Backends that cannot enforce the loop report `ab_loop: false` in
    /// [`MediaBackend::caps`] and the controller emulates it by seeking.
    fn set_ab_loop(
        &mut self,
        _a: Option<Duration>,
        _b: Option<Duration>,
    ) -> Result<(), MediaError> {
        Err(MediaError::unsupported("A-B loop"))
    }

    /// Poll the backend for current playback facts. Called every frame by the
    /// controller; must be cheap and non-blocking.
    fn snapshot(&self) -> BackendSnapshot {
        BackendSnapshot::default()
    }

    /// Shut the backend down, releasing all media and native resources.
    fn shutdown(&mut self) {}
}

/// A boxed, shared backend handle.
pub type BoxedBackend = Box<dyn MediaBackend + Send>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A minimal backend overriding nothing but `name`/`caps`/`open`.
    struct TinyBackend {
        calls: Arc<AtomicUsize>,
    }

    impl MediaBackend for TinyBackend {
        fn name(&self) -> &str {
            "tiny"
        }

        fn caps(&self) -> BackendCaps {
            BackendCaps {
                video: false,
                seek: false,
                ..BackendCaps::default()
            }
        }

        fn open(&mut self, _source: &str) -> Result<(), MediaError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn play(&mut self) -> Result<(), MediaError> {
            Ok(())
        }

        fn pause(&mut self) -> Result<(), MediaError> {
            Ok(())
        }

        fn stop(&mut self) -> Result<(), MediaError> {
            Ok(())
        }
    }

    #[test]
    fn defaults_are_safe_and_object_safe() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut backend: BoxedBackend = Box::new(TinyBackend {
            calls: calls.clone(),
        });

        assert_eq!(backend.name(), "tiny");
        // Trait defaults return Unsupported, never panic.
        assert!(
            matches!(
                backend.seek(Duration::from_secs(1)),
                Err(MediaError::Unsupported(_))
            ),
            "seek on tiny backend should fail"
        );
        backend.shutdown();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn open_and_snapshot_flow() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut backend: BoxedBackend = Box::new(TinyBackend {
            calls: calls.clone(),
        });
        backend.open("test.mp3").expect("open should succeed");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let snap = backend.snapshot();
        assert!(snap.position.is_none());
        assert!(snap.duration.is_none());
    }

    #[test]
    fn default_caps() {
        let caps = BackendCaps::default();
        assert!(caps.video && caps.seek && caps.rate && caps.volume);
        assert!(!caps.equalizer && !caps.ab_loop);
    }
}
