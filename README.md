# VLC-Rust Modern

A Windows-focused media player written in Rust that preserves VLC's proven
media workflows and wraps them in a modern, GPU-rendered UI.

Primary target: **Windows 10/11 (x64)**. The pure-Rust core and the stub
backend compile on any platform, which keeps development and CI frictionless.

![CI](https://github.com/sayem-commits/VLC/actions/workflows/ci.yml/badge.svg)
![Pages](https://github.com/sayem-commits/VLC/actions/workflows/pages.yml/badge.svg)

- **Floating translucent transport bar** that hides while you watch (or **pin** it), drawn with crisp **vector icons**
- **Smooth scrubbing** with live hover-time preview and throttled seeking
- **Native file dialogs** (`O`) with a **recent files** list, plus drag & drop anywhere
- **On-screen display** feedback for seek, volume, speed, loop and bookmarks
- **Click the video to pause** · **double-click for fullscreen** — like every modern player
- **Chapter / playlist drawer** with **live search filter**, durations, bookmarks, loop one/all and shuffle
- **Subtitle & audio track selectors**, external `.srt`/`.ass` loading
- **Playback speed** (0.25×–4×) and a 10-band **equalizer** with classic presets
- **A-B loop** — enforced by the backend when supported, emulated by the core otherwise
- **Hardware-acceleration toggle** (recreates the libvlc runtime with `--avcodec-hw`)
- **Drag & drop** anywhere in the window and full **VLC-style keyboard shortcuts**

The player ships two backends behind one `MediaBackend` trait:

| Crate | Purpose | Needs VLC installed? |
|---|---|---|
| `backend-stub` | Simulated playback for tests, CI and demo mode. **Default.** | No |
| `backend-libvlc` | Real playback; loads `libvlc.dll` at runtime via `dlopen` (feature `libvlc`). | At runtime only |

Because nothing links against VLC at build time, `cargo check --workspace` and
`cargo test` succeed on a bare machine with **no C/VLC SDK installed**.

## Quick start

```sh
# Demo build — compiles anywhere, no VLC needed
cargo run -p ui-egui

# Real playback through libvlc (no build-time SDK, runtime dlopen)
cargo run -p ui-egui --features libvlc
```

Requires a stable Rust toolchain (edition 2021). The UI is `eframe`/`egui`
(GPU rendered, targeting 60+ FPS with near-zero CPU when idle).

## Architecture

```text
VLC/                          Cargo workspace
├── player-core/              Media state machine, playlist, bookmarks & A-B loop,
│                             equalizer presets, track state, MediaBackend trait.
├── backend-stub/             Dependency-free simulated backend (tests, CI, demo).
├── backend-libvlc/           libvlc FFI, resolved at runtime with libloading.
│                             Feature "libvlc"; graceful, panic-free when absent.
├── ui-egui/                  eframe/egui desktop UI (floating bar, drawers, EQ…).
├── site/                     Static showcase deployed to GitHub Pages.
└── .github/workflows/        ci.yml (fmt/clippy/test) and pages.yml (Pages).
```

`player-core` owns all behaviour: a `PlaybackState` state machine with legal
transition rules, the playlist model, A-B loop semantics, equalizer presets and
track state. Backends implement the object-safe `MediaBackend` trait — every
method has a real, safe default, so a minimal backend overrides only what it
supports and `todo!()`/`unimplemented!()` never appear in public traits.

### Backend selection at runtime

`ui-egui` tries `backend-libvlc::create_backend()` first (when built with the
feature) and falls back to `backend-stub` with a clear "demo mode" badge if the
VLC runtime is missing — the app **never panics** on missing DLLs; it surfaces
actionable diagnostics instead.

## libvlc runtime detection

The `libvlc` backend resolves the VLC shared library **at runtime**:

| Platform | Library searched for |
|---|---|
| **Windows** | **`libvlc.dll` — e.g. `C:\Program Files\VideoLAN\VLC\libvlc.dll`** |
| macOS | `libvlc.dylib` (detected too, for contributors building off-Windows) |
| Linux | `libvlc.so.5` (detected too, for contributors building off-Windows) |

Search order:

1. `VLC_LIBVLC_PATH` env var — full path to the library file **or** the
   directory containing it;
2. well-known per-platform install locations (see `backend-libvlc/src/detect.rs`);
3. bare `dlopen` names (`libvlc.so.5`, `libvlc.dylib`, `libvlc.dll`), which also
   consult the OS loader search path.

If VLC cannot find its plugin modules, set `VLC_PLUGIN_PATH` to the directory
that contains the `plugins` folder contents. Installing the
[VLC media player](https://www.videolan.org/vlc/) is the simplest way to satisfy
everything.

Hardware-accelerated decoding is on by default; the toggle in
**Help & Settings** recreates the instance with `--avcodec-hw=none` when
disabled (playback restarts).

## Keyboard shortcuts (VLC-style)

| Key | Action |
|---|---|
| `Space` | Play / pause |
| `S` | Stop |
| `F` | Fullscreen |
| `←` / `→` | Seek −10 s / +10 s (Shift: 3 s, Ctrl: 60 s) |
| `↑` / `↓` | Volume |
| `M` | Mute |
| `N` / `P` | Next / previous |
| `L` | Loop Off → All → One |
| `R` | Shuffle |
| `B` / `V` | Cycle audio track / subtitles |
| `E` | Equalizer |
| `O` | Open files (native dialog) |
| `I` | Open URL or path |
| `F1` | Help & settings |

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI (`.github/workflows/ci.yml`) runs fmt + clippy + tests on `windows-latest`
— including with `backend-libvlc/libvlc` enabled *without* the VLC SDK
installed, proving the FFI compiles clean without any VLC tooling. The static
showcase site (`site/`) deploys automatically to GitHub Pages
(`.github/workflows/pages.yml`).

## Settings that persist

Volume, loop mode, shuffle, the transport-bar pin and the hardware-decoding
preference are saved to `%APPDATA%\VLC-Rust Modern\settings.cfg` and restored
on launch, together with the last ten opened sources (shown under *Recent* in
the Open dialog window).

## Video output

With the `libvlc` feature, video is rendered by libvlc in its own window (the
default VLC video output), while the egui window acts as the full remote
control — exactly like VLC's standalone controller. Embedding the video surface
into the egui window via `libvlc_media_player_set_hwnd` / `set_nsobject` /
`set_xwindow` is the planned next step for the video pane.

## License

MIT — see [LICENSE](LICENSE). This project is independent and inspired by
VLC's workflows; it is not affiliated with VideoLAN.
