//! # backend-libvlc
//!
//! A real `libvlc` playback backend that loads the VLC runtime **at runtime**
//! via `dlopen`/`LoadLibrary` (through `libloading`). This means:
//!
//! * building never requires the VLC SDK, headers, or import libraries —
//!   the crate compiles and runs its tests anywhere;
//! * a missing runtime is reported as a graceful `Err` with actionable
//!   diagnostics ([`detect::RuntimeProbe`]) — the crate never panics.
//!
//! ## Feature flags
//!
//! * **default** — ships only the detection module; [`create_backend`]
//!   returns a descriptive [`MediaError::BackendUnavailable`].
//! * **`libvlc`** — compiles the full FFI integration ([`ffi`]) and the real
//!   [`backend::LibVlcBackend`].
//!
//! ## Runtime requirements
//!
//! | Platform | Library searched for |
//! |----------|----------------------|
//! | Windows  | `libvlc.dll` (e.g. `C:\Program Files\VideoLAN\VLC\libvlc.dll`) |
//! | macOS    | `libvlc.dylib` (e.g. `/Applications/VLC.app/Contents/MacOS/lib/libvlc.dylib`) |
//! | Linux    | `libvlc.so.5` (shipped by the `vlc`/`libvlc` packages) |
//!
//! Set `VLC_LIBVLC_PATH` to the full library path (or containing directory)
//! to override the search, and `VLC_PLUGIN_PATH` if VLC cannot find its
//! plugin modules. Installing the [VLC media player](https://www.videolan.org/vlc/)
//! is the simplest way to satisfy both.
//!
//! ```no_run
//! # #[cfg(feature = "libvlc")]
//! # {
//! use backend_libvlc::create_backend;
//!
//! match create_backend() {
//!     Ok(_backend) => { /* use player_core::MediaBackend methods */ }
//!     Err(err) => eprintln!("{err}"),
//! }
//! # }
//! ```

#![deny(clippy::panic)]
#![warn(missing_debug_implementations)]

pub mod detect;

/// The real FFI integration (only compiled with the `libvlc` feature).
#[cfg(feature = "libvlc")]
pub mod ffi;

/// The libvlc-backed [`player_core::MediaBackend`] implementation.
#[cfg(feature = "libvlc")]
pub mod backend;

use player_core::error::MediaError;

/// Try to create a libvlc playback backend with VLC's default behaviour
/// (hardware acceleration enabled).
///
/// * With the `libvlc` feature: loads the runtime, resolves all symbols and
///   returns a boxed backend, or a descriptive error if libvlc is missing.
/// * Without the feature: always returns [`MediaError::BackendUnavailable`]
///   explaining how to enable the feature and what runtime files are needed.
pub fn create_backend() -> Result<player_core::BoxedBackend, MediaError> {
    create_backend_with_hw_accel(true)
}

/// Like [`create_backend`], but with an explicit hardware-decoding
/// preference. `false` passes `--avcodec-hw=none` to the libvlc instance.
#[cfg(feature = "libvlc")]
pub fn create_backend_with_hw_accel(
    hw_accel: bool,
) -> Result<player_core::BoxedBackend, MediaError> {
    let probe = detect::RuntimeProbe::probe();
    let api = ffi::VlcApi::load(probe.lib_path.as_deref())
        .map_err(|detail| {
            let mut msg = String::from("libvlc runtime is not available.\n");
            msg.push_str(&probe.diagnostics());
            msg.push('\n');
            msg.push_str("loader error:\n  ");
            msg.push_str(&detail);
            MediaError::backend(msg)
        })?;
    let backend = backend::LibVlcBackend::new(api, hw_accel)?;
    Ok(Box::new(backend))
}

/// Without the `libvlc` feature there is no FFI to compile — fall back to a
/// clear, helpful error instead.
#[cfg(not(feature = "libvlc"))]
pub fn create_backend_with_hw_accel(
    _hw_accel: bool,
) -> Result<player_core::BoxedBackend, MediaError> {
    let probe = detect::RuntimeProbe::probe();
    Err(MediaError::backend(format!(
        "backend-libvlc was built without the `libvlc` feature, so the native \
         VLC integration is not compiled in.\n\
         Rebuild with `cargo run -p ui-egui --features libvlc`.\n\n{}",
        probe.diagnostics()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_backend_never_panics() {
        // With or without the feature and with or without VLC installed,
        // this must return either a backend or a descriptive error.
        let result = create_backend();
        if let Err(err) = result {
            let text = err.to_string();
            assert!(!text.is_empty());
            if cfg!(not(feature = "libvlc")) {
                assert!(text.contains("libvlc"));
            }
        }
    }

    #[test]
    fn detection_is_deterministic() {
        let a = detect::RuntimeProbe::probe();
        let b = detect::RuntimeProbe::probe();
        assert_eq!(a, b);
    }
}
