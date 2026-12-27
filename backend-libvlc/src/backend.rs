//! The real libvlc-backed [`MediaBackend`] implementation (feature `libvlc`).
//!
//! Design notes:
//!
//! * One `libvlc_instance_t` and one `libvlc_media_player_t` per backend;
//!   media objects are created per `open` and released on replace/shutdown.
//! * All C pointers are owned exclusively by this struct, null-checked before
//!   every use, and released exactly once in `Drop` (player → media →
//!   instance).
//! * libvlc 3.x has no A-B loop API, so the backend reports
//!   `caps.ab_loop = false` and `player-core` emulates the loop by seeking.
//! * Track lists are polled through `libvlc_*_track_description` and cached;
//!   the cache refreshes only when VLC's reported track counts change, so
//!   per-frame polling stays cheap.
//! * External subtitles: `libvlc_media_slaves_add` must be called before
//!   playback starts (per the 3.0.x header). Subtitles added while playing
//!   therefore trigger a quick reload of the same source with the new slave,
//!   restoring the previous position — mirroring what VLC's GUI does.

use std::ffi::{CStr, CString};
use std::os::raw::c_int;
use std::sync::Mutex;
use std::time::Duration;

use player_core::backend::{BackendCaps, BackendSnapshot, MediaBackend};
use player_core::error::MediaError;
use player_core::tracks::{AudioTrack, SubtitleTrack, TrackList};

use crate::ffi::{
    cstring, LibVlcInstance, LibVlcMedia, LibVlcMediaPlayer, LibVlcTrackDescription, VlcApi,
    LIBVLC_MEDIA_SLAVE_TYPE_SUBTITLE,
};

/// Highest slave priority per the 3.0.x header (`0..=4`).
const SUBTITLE_SLAVE_PRIORITY: u32 = 4;

/// (audio_count, spu_count, cached list)
type TrackCache = (i32, i32, TrackList);

/// Playback backend backed by a real libvlc runtime (loaded via dlopen).
#[derive(Debug)]
pub struct LibVlcBackend {
    api: VlcApi,
    instance: *mut LibVlcInstance,
    player: *mut LibVlcMediaPlayer,
    media: *mut LibVlcMedia,
    source: Option<String>,
    /// Subtitle files queued for the current media (attached as slaves).
    pending_subtitles: Vec<String>,
    /// Whether `libvlc_media_player_play` has been called for the current media.
    started: bool,
    /// Cached track data keyed by VLC's reported track counts.
    track_cache: Mutex<TrackCache>,
}

// SAFETY: libvlc's public API is thread-safe. All raw pointers above are
// owned exclusively by this struct, are never shared with callbacks, and are
// only accessed through `&mut self` (MediaBackend methods) or `&self`
// (snapshot). Moving the struct between threads therefore cannot create data
// races, which is exactly what `Send` promises.
unsafe impl Send for LibVlcBackend {}

impl LibVlcBackend {
    /// Create a backend from a loaded symbol table.
    ///
    /// Instantiates the libvlc core and a media player. `hw_accel == false`
    /// disables hardware decoding by passing `--avcodec-hw=none` at instance
    /// creation (libvlc reads decoder options once at startup); `true` leaves
    /// VLC's default (auto) behaviour.
    pub fn new(api: VlcApi, hw_accel: bool) -> Result<Self, MediaError> {
        // Build the libvlc argv. CString owns its buffer, so it outlives the
        // libvlc_new call below.
        let mut args: Vec<CString> = Vec::new();
        if !hw_accel {
            args.push(cstring("--avcodec-hw=none").map_err(MediaError::backend)?);
        }
        let argv: Vec<*const std::os::raw::c_char> =
            args.iter().map(|a| a.as_ptr()).collect();

        // SAFETY: `libvlc_new` reads exactly `argc` entries from `argv`.
        // With no arguments we pass a NULL pointer, which libvlc never
        // dereferences when argc == 0 (verified against the 3.0.x
        // implementation).
        let instance: *mut LibVlcInstance = unsafe {
            let ptr = if argv.is_empty() {
                std::ptr::null()
            } else {
                argv.as_ptr()
            };
            (api.libvlc_new)(argv.len() as c_int, ptr)
        };
        if instance.is_null() {
            return Err(MediaError::backend(format!(
                "libvlc_new failed: {}",
                Self::errmsg(&api)
            )));
        }

        // SAFETY: `instance` is a valid, non-null handle returned by
        // libvlc_new above; media_player_new only reads it.
        let player = unsafe { (api.libvlc_media_player_new)(instance) };
        if player.is_null() {
            // SAFETY: releasing the instance we just created.
            unsafe { (api.libvlc_release)(instance) };
            return Err(MediaError::backend(format!(
                "libvlc_media_player_new failed: {}",
                Self::errmsg(&api)
            )));
        }

        Ok(Self {
            api,
            instance,
            player,
            media: std::ptr::null_mut(),
            source: None,
            pending_subtitles: Vec::new(),
            started: false,
            track_cache: Mutex::new((0, 0, TrackList::default())),
        })
    }

    /// Best-effort copy of libvlc's last error message for this thread.
    fn errmsg(api: &VlcApi) -> String {
        // SAFETY: libvlc_errmsg returns a thread-local C string owned by
        // libvlc; we copy it immediately and never hold the pointer.
        unsafe {
            let ptr = (api.libvlc_errmsg)();
            if ptr.is_null() {
                "unknown libvlc error".to_string()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    fn require_player(&self) -> Result<*mut LibVlcMediaPlayer, MediaError> {
        if self.player.is_null() {
            return Err(MediaError::backend("libvlc player not initialized"));
        }
        Ok(self.player)
    }

    fn require_media(&self) -> Result<*mut LibVlcMedia, MediaError> {
        if self.media.is_null() {
            return Err(MediaError::NotLoaded);
        }
        Ok(self.media)
    }

    /// Current position in ms, or `None` when unknown (negative values).
    fn time_ms(&self) -> Option<u64> {
        let player = self.require_player().ok()?;
        // SAFETY: player is a valid handle owned by this backend.
        let ms = unsafe { (self.api.libvlc_media_player_get_time)(player) };
        if ms < 0 {
            None
        } else {
            Some(ms as u64)
        }
    }

    /// Total length in ms, or `None` when unknown / live.
    fn length_ms(&self) -> Option<u64> {
        let player = self.require_player().ok()?;
        // SAFETY: player is a valid handle owned by this backend.
        let ms = unsafe { (self.api.libvlc_media_player_get_length)(player) };
        if ms <= 0 {
            None
        } else {
            Some(ms as u64)
        }
    }

    /// Convert a local path to a `file://` URI (percent-encoded) so it can be
    /// passed to `libvlc_media_slaves_add`, which requires a valid scheme.
    /// Already-URI-like inputs are passed through unchanged.
    fn file_uri(path: &str) -> Result<String, MediaError> {
        if path.contains("://") {
            return Ok(path.to_string());
        }
        let mut uri = String::from("file://");
        if !path.starts_with('/') {
            uri.push('/');
        }
        for byte in path.as_bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                    uri.push(*byte as char)
                }
                _ => uri.push_str(&format!("%{byte:02X}")),
            }
        }
        Ok(uri)
    }

    /// Attach one subtitle file to a media object as a slave.
    /// Must be called *before* the media starts playing.
    fn attach_subtitle_slave(&self, media: *mut LibVlcMedia, path: &str) -> Result<(), MediaError> {
        let uri = Self::file_uri(path)?;
        let uri_c = cstring(&uri).map_err(MediaError::load)?;
        // SAFETY: `media` is a valid handle owned by this backend; `uri_c`
        // outlives the call.
        let rc = unsafe {
            (self.api.libvlc_media_slaves_add)(
                media,
                LIBVLC_MEDIA_SLAVE_TYPE_SUBTITLE,
                SUBTITLE_SLAVE_PRIORITY,
                uri_c.as_ptr(),
            )
        };
        if rc != 0 {
            return Err(MediaError::load(format!(
                "libvlc refused subtitle slave `{path}` (rc={rc})"
            )));
        }
        Ok(())
    }

    /// (Re)create the media object for `source`, attach all pending subtitle
    /// slaves, and hand it to the media player. Does not clear
    /// `pending_subtitles` — callers decide whether this is a fresh open or a
    /// reload.
    fn open_media(&mut self, source: &str) -> Result<(), MediaError> {
        let player = self.require_player()?;

        // Stop current playback and drop the previous media object.
        if self.started {
            // SAFETY: player is owned by this backend; stop is idempotent.
            unsafe { (self.api.libvlc_media_player_stop)(player) };
            self.started = false;
        }
        if !self.media.is_null() {
            // SAFETY: we own this media object and release it exactly once.
            unsafe { (self.api.libvlc_media_release)(self.media) };
            self.media = std::ptr::null_mut();
        }

        let source_c = cstring(source).map_err(MediaError::load)?;
        // SAFETY: `instance` is valid (checked at construction and never
        // nulled afterwards); `source_c` outlives the call.
        let media = unsafe {
            if source.contains("://") {
                (self.api.libvlc_media_new_location)(self.instance, source_c.as_ptr())
            } else {
                (self.api.libvlc_media_new_path)(self.instance, source_c.as_ptr())
            }
        };
        if media.is_null() {
            return Err(MediaError::load(format!(
                "libvlc could not create media for `{source}`: {}",
                Self::errmsg(&self.api)
            )));
        }
        self.media = media;

        for sub in &self.pending_subtitles {
            // Non-fatal: a bad subtitle file must not break opening the media.
            let _ = self.attach_subtitle_slave(media, sub);
        }

        // SAFETY: both handles are valid and owned by this backend.
        unsafe { (self.api.libvlc_media_player_set_media)(player, media) };
        self.track_cache.lock().unwrap_or_else(|e| e.into_inner()).2 = TrackList::default();
        Ok(())
    }

    /// Reload the current source (used when subtitles are added while
    /// playing), restoring the previous position.
    fn reload_with_slaves(&mut self) -> Result<(), MediaError> {
        let source = self.source.clone().ok_or(MediaError::NotLoaded)?;
        let position = self.time_ms();
        self.open_media(&source)?;
        self.play()?;
        if let Some(ms) = position {
            self.seek(Duration::from_millis(ms))?;
        }
        Ok(())
    }

    /// Read a `libvlc_track_description_t` linked list into `(id, name)`
    /// pairs and release the C-side list. Null-safe at every step.
    fn collect_track_descriptions(&self, head: *mut LibVlcTrackDescription) -> Vec<(i32, String)> {
        let mut out = Vec::new();
        let mut cursor = head;
        while !cursor.is_null() {
            // SAFETY: libvlc guarantees `cursor` points into a valid, NUL-
            // terminated linked list until *_release is called; we only read
            // through addr_of! and copy data out.
            let id = unsafe { std::ptr::addr_of!((*cursor).i_id).read() };
            let name_ptr = unsafe { std::ptr::addr_of!((*cursor).psz_name).read() };
            if !name_ptr.is_null() {
                // SAFETY: libvlc guarantees a valid C string here.
                let name = unsafe { CStr::from_ptr(name_ptr) }
                    .to_string_lossy()
                    .into_owned();
                out.push((id, name));
            }
            cursor = unsafe { std::ptr::addr_of!((*cursor).p_next).read() };
        }
        if !head.is_null() {
            // SAFETY: releasing the list libvlc gave us, exactly once.
            unsafe { (self.api.libvlc_track_description_list_release)(head) };
        }
        out
    }

    /// Rebuild the track cache from libvlc's current descriptions.
    fn rebuild_track_cache(&self, audio_count: i32, spu_count: i32) -> TrackList {
        let player = match self.require_player() {
            Ok(p) => p,
            Err(_) => return TrackList::default(),
        };

        let mut tracks = TrackList::default();

        if audio_count > 0 {
            // SAFETY: player valid; libvlc allocates a fresh list we own.
            let head = unsafe { (self.api.libvlc_audio_get_track_description)(player) };
            for (index, (id, name)) in self
                .collect_track_descriptions(head)
                .into_iter()
                .filter(|(id, _)| *id >= 0)
                .enumerate()
            {
                tracks.audio.push(AudioTrack {
                    id: id as u32,
                    name: if name.is_empty() {
                        format!("Audio track {}", index + 1)
                    } else {
                        name
                    },
                    language: None,
                    selected: false,
                });
            }
        }

        if spu_count > 0 {
            // SAFETY: same contract as the audio description list.
            let head = unsafe { (self.api.libvlc_video_get_spu_description)(player) };
            for (index, (id, name)) in self
                .collect_track_descriptions(head)
                .into_iter()
                .filter(|(id, _)| *id >= 0)
                .enumerate()
            {
                tracks.subtitle.push(SubtitleTrack {
                    id: id as u32,
                    name: if name.is_empty() {
                        format!("Subtitle track {}", index + 1)
                    } else {
                        name
                    },
                    language: None,
                    selected: false,
                });
            }
        }

        tracks
    }
}

impl MediaBackend for LibVlcBackend {
    fn name(&self) -> &str {
        "libvlc"
    }

    fn caps(&self) -> BackendCaps {
        BackendCaps {
            video: true,
            seek: true,
            rate: true,
            volume: true,
            equalizer: true,
            // libvlc 3.x exposes no A-B loop API; the controller emulates it.
            ab_loop: false,
            external_subtitles: true,
        }
    }

    fn open(&mut self, source: &str) -> Result<(), MediaError> {
        self.pending_subtitles.clear();
        self.open_media(source)?;
        self.source = Some(source.to_string());
        Ok(())
    }

    fn play(&mut self) -> Result<(), MediaError> {
        let player = self.require_player()?;
        if self.media.is_null() {
            return Err(MediaError::NotLoaded);
        }
        if !self.started {
            // SAFETY: player + media handles are owned by this backend.
            let rc = unsafe { (self.api.libvlc_media_player_play)(player) };
            if rc != 0 {
                return Err(MediaError::load(format!(
                    "libvlc failed to start playback: {}",
                    Self::errmsg(&self.api)
                )));
            }
            self.started = true;
        } else {
            // SAFETY: set_pause(0) resumes playback; player handle is valid.
            unsafe { (self.api.libvlc_media_player_set_pause)(player, 0) };
        }
        Ok(())
    }

    fn pause(&mut self) -> Result<(), MediaError> {
        let player = self.require_player()?;
        if self.started {
            // SAFETY: set_pause(1) pauses; player handle is valid.
            unsafe { (self.api.libvlc_media_player_set_pause)(player, 1) };
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<(), MediaError> {
        let player = self.require_player()?;
        if self.started {
            // SAFETY: stop is safe on a valid player handle.
            unsafe { (self.api.libvlc_media_player_stop)(player) };
            self.started = false;
        }
        Ok(())
    }

    fn seek(&mut self, position: Duration) -> Result<(), MediaError> {
        let player = self.require_player()?;
        let ms = position.as_millis().min(i64::MAX as u128) as i64;
        // SAFETY: player handle is valid; set_time clamps internally.
        unsafe { (self.api.libvlc_media_player_set_time)(player, ms) };
        Ok(())
    }

    fn set_rate(&mut self, rate: f32) -> Result<(), MediaError> {
        let player = self.require_player()?;
        let rate = rate.clamp(0.25, 4.0);
        // SAFETY: player handle is valid.
        unsafe { (self.api.libvlc_media_player_set_rate)(player, rate) };
        Ok(())
    }

    fn set_volume(&mut self, volume: f32) -> Result<(), MediaError> {
        let player = self.require_player()?;
        let pct = (volume.clamp(0.0, 1.0) * 100.0).round() as c_int;
        // SAFETY: player handle is valid; libvlc_audio_set_volume takes 0..=100.
        unsafe { (self.api.libvlc_audio_set_volume)(player, pct) };
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), MediaError> {
        let player = self.require_player()?;
        // SAFETY: player handle is valid.
        unsafe { (self.api.libvlc_audio_set_mute)(player, muted as c_int) };
        Ok(())
    }

    fn set_audio_track(&mut self, track_id: Option<u32>) -> Result<(), MediaError> {
        let player = self.require_player()?;
        self.require_media()?;
        let id = track_id.map(|t| t as c_int).unwrap_or(-1);
        // SAFETY: player handle is valid. -1 deselects; otherwise a track id
        // previously reported through the track description list.
        let rc = unsafe { (self.api.libvlc_audio_set_track)(player, id) };
        if rc != 0 {
            return Err(MediaError::unsupported(format!(
                "libvlc rejected audio track {id}"
            )));
        }
        let mut cache = self.track_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.2.selected_audio = track_id;
        for t in &mut cache.2.audio {
            t.selected = Some(t.id) == track_id;
        }
        Ok(())
    }

    fn set_subtitle_track(&mut self, track_id: Option<u32>) -> Result<(), MediaError> {
        let player = self.require_player()?;
        self.require_media()?;
        let id = track_id.map(|t| t as c_int).unwrap_or(-1);
        // SAFETY: player handle is valid. -1 disables subtitles.
        let rc = unsafe { (self.api.libvlc_video_set_spu)(player, id) };
        if rc != 0 {
            return Err(MediaError::unsupported(format!(
                "libvlc rejected subtitle track {id}"
            )));
        }
        let mut cache = self.track_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.2.selected_subtitle = track_id;
        for t in &mut cache.2.subtitle {
            t.selected = Some(t.id) == track_id;
        }
        Ok(())
    }

    fn add_subtitle_file(&mut self, path: &str) -> Result<(), MediaError> {
        let media = self.require_media()?;
        self.pending_subtitles.push(path.to_string());
        if !self.started {
            // Not playing yet: attach directly, VLC picks it up on play.
            self.attach_subtitle_slave(media, path)
        } else {
            // Playing: slaves must be added before playback, so reload the
            // same source with all pending subtitles (position is restored).
            self.reload_with_slaves()
        }
    }

    fn set_equalizer(&mut self, gains: Option<[f32; 10]>) -> Result<(), MediaError> {
        let player = self.require_player()?;
        let Some(gains) = gains else {
            // SAFETY: passing a NULL equalizer is documented as "disable the
            // equalizer for this media player" in the 3.0.x header.
            unsafe { (self.api.libvlc_media_player_set_equalizer)(player, std::ptr::null_mut()) };
            return Ok(());
        };

        // SAFETY: creates a fresh zeroed equalizer we own.
        let eq = unsafe { (self.api.libvlc_audio_equalizer_new)() };
        if eq.is_null() {
            return Err(MediaError::unsupported(
                "libvlc could not create the equalizer",
            ));
        }
        let bands = unsafe { (self.api.libvlc_audio_equalizer_get_band_count)() } as usize;
        for (index, db) in gains.iter().enumerate().take(bands.min(10)) {
            // SAFETY: `eq` is a valid handle owned by this scope.
            unsafe {
                (self.api.libvlc_audio_equalizer_set_amp_at_index)(
                    eq,
                    db.clamp(-20.0, 20.0),
                    index as u32,
                );
            }
        }
        // SAFETY: applying then releasing the equalizer we own; set_equalizer
        // copies the settings, so releasing right after is correct.
        let rc = unsafe { (self.api.libvlc_media_player_set_equalizer)(player, eq) };
        unsafe { (self.api.libvlc_audio_equalizer_release)(eq) };
        if rc != 0 {
            return Err(MediaError::unsupported(
                "libvlc rejected the equalizer settings",
            ));
        }
        Ok(())
    }

    fn snapshot(&self) -> BackendSnapshot {
        let playing = match self.require_player() {
            Ok(player) => {
                // SAFETY: player handle is valid; is_playing is a cheap query.
                unsafe { (self.api.libvlc_media_player_is_playing)(player) == 1 }
            }
            Err(_) => false,
        };
        let rate = match self.require_player() {
            Ok(player) => {
                // SAFETY: player handle is valid.
                unsafe { (self.api.libvlc_media_player_get_rate)(player) }
            }
            Err(_) => 1.0,
        };
        let volume = match self.require_player() {
            Ok(player) => {
                // SAFETY: player handle is valid. -1 means "unknown" in VLC.
                let pct = unsafe { (self.api.libvlc_audio_get_volume)(player) };
                if pct < 0 {
                    None
                } else {
                    Some(pct as f32 / 100.0)
                }
            }
            Err(_) => None,
        };

        // Refresh the track cache only when VLC's reported counts changed.
        // The new counts are stored in the cache itself, so only the list is
        // returned here.
        let tracks = {
            let mut cache = self.track_cache.lock().unwrap_or_else(|e| e.into_inner());
            if self.media.is_null() {
                let fresh = TrackList::default();
                *cache = (0, 0, fresh.clone());
                fresh
            } else {
                let new_audio = match self.require_player() {
                    Ok(player) => {
                        // SAFETY: player handle is valid.
                        unsafe { (self.api.libvlc_audio_get_track_count)(player) }
                    }
                    Err(_) => 0,
                };
                let new_spu = match self.require_player() {
                    Ok(player) => {
                        // SAFETY: player handle is valid.
                        unsafe { (self.api.libvlc_video_get_spu_count)(player) }
                    }
                    Err(_) => 0,
                };
                if new_audio != cache.0 || new_spu != cache.1 {
                    let fresh = self.rebuild_track_cache(new_audio, new_spu);
                    *cache = (new_audio, new_spu, fresh.clone());
                    fresh
                } else {
                    cache.2.clone()
                }
            }
        };

        BackendSnapshot {
            position: self.time_ms().map(Duration::from_millis),
            duration: self.length_ms().map(Duration::from_millis),
            playing: Some(playing),
            rate: Some(rate),
            volume,
            tracks: Some(tracks),
        }
    }

    fn shutdown(&mut self) {
        if !self.player.is_null() {
            // SAFETY: player handle is owned and used exactly once here.
            unsafe { (self.api.libvlc_media_player_stop)(self.player) };
        }
        // Full teardown happens in Drop; shutdown is an explicit "stop and
        // forget the media" for backend swaps, while Drop releases memory.
        if !self.media.is_null() {
            // SAFETY: we own the media object.
            unsafe { (self.api.libvlc_media_release)(self.media) };
            self.media = std::ptr::null_mut();
        }
        self.source = None;
        self.pending_subtitles.clear();
        self.started = false;
    }
}

impl Drop for LibVlcBackend {
    fn drop(&mut self) {
        // SAFETY: all three handles are owned by this struct and released
        // exactly once, in dependency order (player → media → instance).
        unsafe {
            if !self.player.is_null() {
                (self.api.libvlc_media_player_stop)(self.player);
                (self.api.libvlc_media_player_release)(self.player);
                self.player = std::ptr::null_mut();
            }
            if !self.media.is_null() {
                (self.api.libvlc_media_release)(self.media);
                self.media = std::ptr::null_mut();
            }
            if !self.instance.is_null() {
                (self.api.libvlc_release)(self.instance);
                self.instance = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uri_encodes_specials() {
        let uri = LibVlcBackend::file_uri("/media/My Movie (1).mkv").expect("uri");
        assert_eq!(uri, "file:///media/My%20Movie%20%281%29.mkv");

        let pass = LibVlcBackend::file_uri("https://example.com/live.m3u8").expect("uri");
        assert_eq!(pass, "https://example.com/live.m3u8");

        let plain = LibVlcBackend::file_uri("simple-name.mp4").expect("uri");
        assert_eq!(plain, "file:///simple-name.mp4");
    }
}
