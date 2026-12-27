//! Raw libvlc 3.x bindings, resolved at **runtime** with `libloading`.
//!
//! Nothing here links against libvlc at build time: the shared library is
//! `dlopen`-ed when the backend is created, so the build never needs the VLC
//! SDK and a missing runtime is a graceful `Err`, never a panic or an
//! instant crash.
//!
//! Signatures were transcribed from the official VLC 3.0.x headers
//! (`include/vlc/libvlc.h`, `libvlc_media.h`, `libvlc_media_player.h`).
//!
//! # Safety notes
//!
//! All libvlc types are opaque; every raw pointer handed to us by libvlc is
//! checked for null before use, and every `unsafe` block carries a SAFETY
//! comment explaining its contract.

use std::ffi::CString;
use std::os::raw::{c_char, c_float, c_int, c_uint};
use std::path::Path;

use libloading::{Library, Symbol};

use crate::detect;

// ---------------------------------------------------------------------------
// Opaque libvlc types (never instantiated in Rust; only used as pointers).
// ---------------------------------------------------------------------------

/// `libvlc_instance_t` — the VLC core instance.
#[repr(C)]
pub struct LibVlcInstance {
    _opaque: [u8; 0],
}
/// `libvlc_media_t` — a playable media descriptor.
#[repr(C)]
pub struct LibVlcMedia {
    _opaque: [u8; 0],
}
/// `libvlc_media_player_t` — the playback engine for one media.
#[repr(C)]
pub struct LibVlcMediaPlayer {
    _opaque: [u8; 0],
}
/// `libvlc_equalizer_t` — an audio equalizer configuration.
#[repr(C)]
pub struct LibVlcEqualizer {
    _opaque: [u8; 0],
}

/// `libvlc_track_description_t` — linked list node describing one track.
/// Field order matches the 3.0.x header exactly (`i_id` first).
#[repr(C)]
pub struct LibVlcTrackDescription {
    pub i_id: c_int,
    pub psz_name: *mut c_char,
    pub p_next: *mut LibVlcTrackDescription,
}

/// `libvlc_media_slave_type_subtitle` (first member of the C enum).
pub const LIBVLC_MEDIA_SLAVE_TYPE_SUBTITLE: c_int = 0;

// ---------------------------------------------------------------------------
// Function pointer types (transcribed from the official headers).
// ---------------------------------------------------------------------------

pub type LibVlcNewFn =
    unsafe extern "C" fn(argc: c_int, argv: *const *const c_char) -> *mut LibVlcInstance;
pub type LibVlcReleaseFn = unsafe extern "C" fn(instance: *mut LibVlcInstance);
pub type LibVlcErrmsgFn = unsafe extern "C" fn() -> *const c_char;

pub type LibVlcMediaNewPathFn =
    unsafe extern "C" fn(instance: *mut LibVlcInstance, path: *const c_char) -> *mut LibVlcMedia;
pub type LibVlcMediaNewLocationFn =
    unsafe extern "C" fn(instance: *mut LibVlcInstance, mrl: *const c_char) -> *mut LibVlcMedia;
pub type LibVlcMediaReleaseFn = unsafe extern "C" fn(media: *mut LibVlcMedia);
pub type LibVlcMediaSlavesAddFn = unsafe extern "C" fn(
    media: *mut LibVlcMedia,
    slave_type: c_int,
    priority: c_uint,
    uri: *const c_char,
) -> c_int;

pub type LibVlcPlayerNewFn =
    unsafe extern "C" fn(instance: *mut LibVlcInstance) -> *mut LibVlcMediaPlayer;
pub type LibVlcPlayerReleaseFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer);
pub type LibVlcPlayerSetMediaFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, media: *mut LibVlcMedia);
pub type LibVlcPlayerPlayFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> c_int;
pub type LibVlcPlayerSetPauseFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, pause: c_int);
pub type LibVlcPlayerStopFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer);
pub type LibVlcPlayerIsPlayingFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> c_int;
pub type LibVlcPlayerGetTimeFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> i64;
pub type LibVlcPlayerSetTimeFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, time: i64);
pub type LibVlcPlayerGetLengthFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> i64;
pub type LibVlcPlayerSetRateFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, rate: c_float) -> c_int;
pub type LibVlcPlayerGetRateFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> c_float;

pub type LibVlcAudioSetVolumeFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, volume: c_int) -> c_int;
pub type LibVlcAudioGetVolumeFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> c_int;
pub type LibVlcAudioSetMuteFn = unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, status: c_int);
pub type LibVlcAudioSetTrackFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, track: c_int) -> c_int;
pub type LibVlcAudioGetTrackCountFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> c_int;
pub type LibVlcAudioGetTrackDescFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> *mut LibVlcTrackDescription;

pub type LibVlcVideoSetSpuFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, spu: c_int) -> c_int;
pub type LibVlcVideoGetSpuCountFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> c_int;
pub type LibVlcVideoGetSpuDescFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer) -> *mut LibVlcTrackDescription;
pub type LibVlcTrackDescReleaseFn =
    unsafe extern "C" fn(head: *mut LibVlcTrackDescription);

pub type LibVlcEqNewFn = unsafe extern "C" fn() -> *mut LibVlcEqualizer;
pub type LibVlcEqNewFromPresetFn = unsafe extern "C" fn(index: c_uint) -> *mut LibVlcEqualizer;
pub type LibVlcEqReleaseFn = unsafe extern "C" fn(equalizer: *mut LibVlcEqualizer);
pub type LibVlcEqSetAmpFn = unsafe extern "C" fn(
    equalizer: *mut LibVlcEqualizer,
    amp: c_float,
    band: c_uint,
) -> c_int;
pub type LibVlcEqBandCountFn = unsafe extern "C" fn() -> c_uint;
pub type LibVlcPlayerSetEqualizerFn =
    unsafe extern "C" fn(player: *mut LibVlcMediaPlayer, equalizer: *mut LibVlcEqualizer) -> c_int;

// ---------------------------------------------------------------------------
// The resolved symbol table.
// ---------------------------------------------------------------------------

/// All libvlc entry points used by the backend, resolved once at load time.
#[derive(Debug)]
pub struct VlcApi {
    /// Keeps the dynamically loaded library alive for as long as the symbols
    /// are used. Must be dropped last.
    _lib: Library,

    pub libvlc_new: LibVlcNewFn,
    pub libvlc_release: LibVlcReleaseFn,
    pub libvlc_errmsg: LibVlcErrmsgFn,

    pub libvlc_media_new_path: LibVlcMediaNewPathFn,
    pub libvlc_media_new_location: LibVlcMediaNewLocationFn,
    pub libvlc_media_release: LibVlcMediaReleaseFn,
    pub libvlc_media_slaves_add: LibVlcMediaSlavesAddFn,

    pub libvlc_media_player_new: LibVlcPlayerNewFn,
    pub libvlc_media_player_release: LibVlcPlayerReleaseFn,
    pub libvlc_media_player_set_media: LibVlcPlayerSetMediaFn,
    pub libvlc_media_player_play: LibVlcPlayerPlayFn,
    pub libvlc_media_player_set_pause: LibVlcPlayerSetPauseFn,
    pub libvlc_media_player_stop: LibVlcPlayerStopFn,
    pub libvlc_media_player_is_playing: LibVlcPlayerIsPlayingFn,
    pub libvlc_media_player_get_time: LibVlcPlayerGetTimeFn,
    pub libvlc_media_player_set_time: LibVlcPlayerSetTimeFn,
    pub libvlc_media_player_get_length: LibVlcPlayerGetLengthFn,
    pub libvlc_media_player_set_rate: LibVlcPlayerSetRateFn,
    pub libvlc_media_player_get_rate: LibVlcPlayerGetRateFn,

    pub libvlc_audio_set_volume: LibVlcAudioSetVolumeFn,
    pub libvlc_audio_get_volume: LibVlcAudioGetVolumeFn,
    pub libvlc_audio_set_mute: LibVlcAudioSetMuteFn,
    pub libvlc_audio_set_track: LibVlcAudioSetTrackFn,
    pub libvlc_audio_get_track_count: LibVlcAudioGetTrackCountFn,
    pub libvlc_audio_get_track_description: LibVlcAudioGetTrackDescFn,

    pub libvlc_video_set_spu: LibVlcVideoSetSpuFn,
    pub libvlc_video_get_spu_count: LibVlcVideoGetSpuCountFn,
    pub libvlc_video_get_spu_description: LibVlcVideoGetSpuDescFn,
    pub libvlc_track_description_list_release: LibVlcTrackDescReleaseFn,

    pub libvlc_audio_equalizer_new: LibVlcEqNewFn,
    pub libvlc_audio_equalizer_new_from_preset: LibVlcEqNewFromPresetFn,
    pub libvlc_audio_equalizer_release: LibVlcEqReleaseFn,
    pub libvlc_audio_equalizer_set_amp_at_index: LibVlcEqSetAmpFn,
    pub libvlc_audio_equalizer_get_band_count: LibVlcEqBandCountFn,
    pub libvlc_media_player_set_equalizer: LibVlcPlayerSetEqualizerFn,
}

impl VlcApi {
    /// Load libvlc and resolve every symbol.
    ///
    /// Resolution order:
    /// 1. `explicit` (usually from [`detect::RuntimeProbe`], which honours
    ///    `VLC_LIBVLC_PATH` and platform install locations),
    /// 2. bare dlopen names for the current platform
    ///    (`libvlc.so.5`, `libvlc.dylib`, `libvlc.dll`), which also consult
    ///    the OS loader search path.
    ///
    /// Every failure is reported as an `Err` with a human-readable message;
    /// nothing panics.
    pub fn load(explicit: Option<&Path>) -> Result<VlcApi, String> {
        let lib = Self::open_library(explicit)?;
        unsafe { Self::resolve_all(lib) }
    }

    fn open_library(explicit: Option<&Path>) -> Result<Library, String> {
        if let Some(path) = explicit {
            // SAFETY: dlopen of a user-provided path; Library::new is the
            // libloading entry point and has no extra contract.
            return unsafe { Library::new(path) }
                .map_err(|e| format!("failed to load {}: {e}", path.display()));
        }
        let mut attempts: Vec<String> = Vec::new();
        for name in detect::library_file_names() {
            // SAFETY: dlopen by bare name (OS loader search path).
            match unsafe { Library::new(name) } {
                Ok(lib) => return Ok(lib),
                Err(e) => attempts.push(format!("{name}: {e}")),
            }
        }
        Err(format!(
            "could not dlopen libvlc under any well-known name.\ntried:\n  {}",
            attempts.join("\n  ")
        ))
    }

    /// Resolve one symbol; `name` must include the trailing NUL byte as
    /// required by `libloading`.
    unsafe fn resolve_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
        let symbol: Symbol<T> = lib
            .get(name)
            .map_err(|e| format!("symbol `{}`: {e}", String::from_utf8_lossy(name)))?;
        Ok(*symbol)
    }

    /// Resolve all required symbols in one pass and bundle them with the
    /// library handle that keeps them alive.
    ///
    /// SAFETY: every call to `resolve_sym` performs `dlsym` on a loaded
    /// library; the resulting function pointers are transcribed from the
    /// official libvlc 3.0.x headers and must match those ABI signatures.
    unsafe fn resolve_all(lib: Library) -> Result<VlcApi, String> {
        macro_rules! sym {
            ($name:literal) => {
                Self::resolve_sym(&lib, concat!($name, "\0").as_bytes())?
            };
        }
        Ok(VlcApi {
            libvlc_new: sym!("libvlc_new"),
            libvlc_release: sym!("libvlc_release"),
            libvlc_errmsg: sym!("libvlc_errmsg"),
            libvlc_media_new_path: sym!("libvlc_media_new_path"),
            libvlc_media_new_location: sym!("libvlc_media_new_location"),
            libvlc_media_release: sym!("libvlc_media_release"),
            libvlc_media_slaves_add: sym!("libvlc_media_slaves_add"),
            libvlc_media_player_new: sym!("libvlc_media_player_new"),
            libvlc_media_player_release: sym!("libvlc_media_player_release"),
            libvlc_media_player_set_media: sym!("libvlc_media_player_set_media"),
            libvlc_media_player_play: sym!("libvlc_media_player_play"),
            libvlc_media_player_set_pause: sym!("libvlc_media_player_set_pause"),
            libvlc_media_player_stop: sym!("libvlc_media_player_stop"),
            libvlc_media_player_is_playing: sym!("libvlc_media_player_is_playing"),
            libvlc_media_player_get_time: sym!("libvlc_media_player_get_time"),
            libvlc_media_player_set_time: sym!("libvlc_media_player_set_time"),
            libvlc_media_player_get_length: sym!("libvlc_media_player_get_length"),
            libvlc_media_player_set_rate: sym!("libvlc_media_player_set_rate"),
            libvlc_media_player_get_rate: sym!("libvlc_media_player_get_rate"),
            libvlc_audio_set_volume: sym!("libvlc_audio_set_volume"),
            libvlc_audio_get_volume: sym!("libvlc_audio_get_volume"),
            libvlc_audio_set_mute: sym!("libvlc_audio_set_mute"),
            libvlc_audio_set_track: sym!("libvlc_audio_set_track"),
            libvlc_audio_get_track_count: sym!("libvlc_audio_get_track_count"),
            libvlc_audio_get_track_description: sym!("libvlc_audio_get_track_description"),
            libvlc_video_set_spu: sym!("libvlc_video_set_spu"),
            libvlc_video_get_spu_count: sym!("libvlc_video_get_spu_count"),
            libvlc_video_get_spu_description: sym!("libvlc_video_get_spu_description"),
            libvlc_track_description_list_release: sym!("libvlc_track_description_list_release"),
            libvlc_audio_equalizer_new: sym!("libvlc_audio_equalizer_new"),
            libvlc_audio_equalizer_new_from_preset: sym!("libvlc_audio_equalizer_new_from_preset"),
            libvlc_audio_equalizer_release: sym!("libvlc_audio_equalizer_release"),
            libvlc_audio_equalizer_set_amp_at_index: sym!(
                "libvlc_audio_equalizer_set_amp_at_index"
            ),
            libvlc_audio_equalizer_get_band_count: sym!("libvlc_audio_equalizer_get_band_count"),
            libvlc_media_player_set_equalizer: sym!("libvlc_media_player_set_equalizer"),
            // Moved in last: every `sym!` above borrows `lib` and the borrow
            // ends before this field is evaluated.
            _lib: lib,
        })
    }
}

/// Build a `CString` without panicking on interior NUL bytes.
pub fn cstring(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| {
        format!("string contains an interior NUL byte and cannot be passed to C: {value:?}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cstring_rejects_interior_nul() {
        assert!(cstring("ok.mp4").is_ok());
        assert!(cstring("bad\0string").is_err());
    }
}
