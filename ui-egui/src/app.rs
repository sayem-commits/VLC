//! The main application: wires [`PlayerController`] to the egui UI.
//!
//! Modern app shell:
//!
//! * **left icon rail** — open files / URL, playlist, equalizer, help
//! * **top strip** — now-playing title, backend badge, fullscreen
//! * **central video surface** — click to pause, double-click for
//!   fullscreen, drag-and-drop target, on-screen display (OSD) feedback
//! * **floating translucent transport bar** — pinnable, hover-to-hide,
//!   vector icons, smooth scrubbing, volume, speed, A-B loop, selectors
//! * **right drawer** — searchable playlist with durations, bookmarks
//!
//! Settings (volume, loop, shuffle, pin, hardware decoding, recents)
//! persist to a small config file between sessions.

use std::cell::Cell;
use std::time::{Duration, Instant};

use eframe::egui;
use player_core::{BoxedBackend, EqualizerPreset, LoopMode, PlaybackState, PlayerController};

use crate::icons::Icon;
use crate::settings::Settings;

/// Distance from the window bottom that counts as "hovering the transport zone".
const TRANSPORT_ZONE_PX: f32 = 160.0;
/// Min interval between live seeks while dragging the scrub bar.
const SCRUB_SEEK_INTERVAL: Duration = Duration::from_millis(120);
/// How long an OSD message stays on screen.
const OSD_LIFETIME: Duration = Duration::from_secs(1);
/// How long an error toast stays visible.
const ERROR_LIFETIME: Duration = Duration::from_secs(6);
/// Seconds without pointer activity before the transport bar hides (while playing).
const AUTO_HIDE_AFTER: Duration = Duration::from_secs(2);
/// Settings flush interval (throttles config writes while dragging sliders).
const SETTINGS_FLUSH_AFTER: Duration = Duration::from_millis(600);

const ACCENT: egui::Color32 = egui::Color32::from_rgb(0xE6, 0x8C, 0x07);
const ACCENT_BG: egui::Color32 = egui::Color32::from_rgba_premultiplied(230, 140, 7, 55);
const HOVER_BG: egui::Color32 = egui::Color32::from_rgba_premultiplied(16, 16, 16, 16);
const TEXT: egui::Color32 = egui::Color32::from_rgb(232, 233, 238);
const TEXT_DIM: egui::Color32 = egui::Color32::from_rgba_premultiplied(150, 150, 150, 150);
const SURFACE: egui::Color32 = egui::Color32::from_rgb(10, 11, 14);

/// Which backend is currently attached to the controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackendKind {
    /// Real playback through libvlc.
    LibVlc,
    /// Simulated playback (demo mode, always available).
    Stub,
}

/// The eframe application.
pub struct VlcApp {
    controller: PlayerController,
    backend_kind: BackendKind,
    hw_accel: bool,
    /// Diagnostics captured when the libvlc backend failed to start.
    libvlc_diagnostics: Option<String>,

    // Panels & windows
    show_playlist: bool,
    show_equalizer: bool,
    show_help: bool,
    show_url: bool,
    url_path: String,
    recents: Vec<String>,

    // Equalizer working copy (10 bands, dB)
    eq_sliders: [f32; 10],
    eq_enabled: bool,
    last_eq: [f32; 10],
    last_eq_enabled: bool,

    // Hover-to-hide controls
    last_activity: Instant,
    controls_alpha: f32,
    last_transport_rect: Option<egui::Rect>,
    controls_pinned: bool,

    // Scrubbing
    scrub_preview: Option<f32>,
    last_scrub_seek: Instant,

    // Feedback
    osd: Option<(String, Instant)>,
    last_error: Option<(String, Instant)>,

    // Misc
    fullscreen: bool,
    last_title_sent: String,
    playlist_filter: String,
    settings_dirty_at: Option<Instant>,
}

impl VlcApp {
    /// Build the app: apply the theme, restore settings, pick the best
    /// available backend and initialise UI state.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.style_mut(apply_modern_theme);

        let saved = Settings::load();
        let hw_accel = saved.hw_accel;
        let (backend, kind, diagnostics) = create_best_backend(hw_accel);

        let mut controller = PlayerController::new();
        controller.set_backend(backend);
        controller.state.set_volume(saved.volume);
        controller.state.loop_mode = match saved.loop_mode {
            1 => LoopMode::All,
            2 => LoopMode::One,
            _ => LoopMode::Off,
        };
        controller.state.shuffle = saved.shuffle;

        Self {
            controller,
            backend_kind: kind,
            hw_accel,
            libvlc_diagnostics: diagnostics,
            show_playlist: false,
            show_equalizer: false,
            show_help: false,
            show_url: false,
            url_path: String::new(),
            recents: saved.recents,
            eq_sliders: [0.0; 10],
            eq_enabled: false,
            last_eq: [0.0; 10],
            last_eq_enabled: false,
            last_activity: Instant::now(),
            controls_alpha: 1.0,
            last_transport_rect: None,
            controls_pinned: saved.pinned,
            scrub_preview: None,
            last_scrub_seek: Instant::now() - SCRUB_SEEK_INTERVAL,
            osd: None,
            last_error: None,
            fullscreen: false,
            last_title_sent: String::new(),
            playlist_filter: String::new(),
            settings_dirty_at: None,
        }
    }

    // -----------------------------------------------------------------------
    // Small helpers (feedback + settings)
    // -----------------------------------------------------------------------

    fn show_error(&mut self, message: impl Into<String>) {
        self.last_error = Some((message.into(), Instant::now()));
    }

    fn show_osd(&mut self, text: impl Into<String>) {
        self.osd = Some((text.into(), Instant::now()));
    }

    fn save_settings_now(&self) {
        let s = Settings {
            volume: self.controller.state.volume,
            hw_accel: self.hw_accel,
            loop_mode: match self.controller.state.loop_mode {
                LoopMode::Off => 0,
                LoopMode::All => 1,
                LoopMode::One => 2,
            },
            shuffle: self.controller.state.shuffle,
            pinned: self.controls_pinned,
            recents: self.recents.clone(),
        };
        s.save();
    }

    fn save_settings_soon(&mut self) {
        self.settings_dirty_at = Some(Instant::now());
    }

    fn push_recent(&mut self, source: String) {
        if source.is_empty() {
            return;
        }
        self.recents.retain(|r| r != &source);
        self.recents.insert(0, source);
        self.recents.truncate(10);
        self.save_settings_now();
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        self.show_osd(if self.fullscreen {
            "Fullscreen"
        } else {
            "Windowed"
        });
    }

    fn cycle_loop(&mut self) {
        self.controller.cycle_loop_mode();
        let label = match self.controller.state.loop_mode {
            LoopMode::Off => "Loop: off",
            LoopMode::All => "Loop: all",
            LoopMode::One => "Loop: one",
        };
        self.show_osd(label);
        self.save_settings_now();
    }

    fn toggle_shuffle_ui(&mut self) {
        self.controller.toggle_shuffle();
        let label = if self.controller.state.shuffle {
            "Shuffle on"
        } else {
            "Shuffle off"
        };
        self.show_osd(label);
        self.save_settings_now();
    }

    fn toggle_pin(&mut self) {
        self.controls_pinned = !self.controls_pinned;
        let label = if self.controls_pinned {
            "Controls pinned"
        } else {
            "Controls auto-hide"
        };
        self.show_osd(label);
        self.save_settings_now();
    }

    fn nudge_volume(&mut self, delta: f32) {
        let vol = (self.controller.state.volume + delta).clamp(0.0, 1.0);
        if let Err(e) = self.controller.set_volume(vol) {
            self.show_error(e.to_string());
        }
        self.show_osd(format!("Volume {}%", (vol * 100.0).round() as u32));
        self.save_settings_soon();
    }

    fn seek_nudge(&mut self, delta: i64) {
        if let Err(e) = self.controller.seek_relative(delta) {
            self.show_error(e.to_string());
            return;
        }
        self.show_osd(format!("{delta:+} s"));
    }

    // -----------------------------------------------------------------------
    // Media opening (native dialogs, URL, drag & drop, recents)
    // -----------------------------------------------------------------------

    /// Open a native multi-file dialog and enqueue everything picked,
    /// playing the first one.
    fn open_files_dialog(&mut self) {
        let files = rfd::FileDialog::new()
            .set_title("Open media")
            .add_filter(
                "Media files",
                &[
                    "mp4", "mkv", "avi", "mov", "webm", "ts", "m2ts", "mp3", "flac", "m4a",
                    "aac", "wav", "ogg", "opus", "wma",
                ],
            )
            .pick_files();
        let Some(files) = files else { return };
        let mut first_index: Option<usize> = None;
        for path in files {
            let source = path.to_string_lossy().into_owned();
            let _ = self.controller.enqueue(source.as_str());
            if first_index.is_none() {
                first_index = Some(self.controller.playlist.len() - 1);
            }
        }
        if let Some(index) = first_index {
            self.play_index_and_note(index);
        }
    }

    /// Open a native single-file dialog for an external subtitle file.
    fn open_subtitle_dialog(&mut self) {
        let file = rfd::FileDialog::new()
            .set_title("Load external subtitle")
            .add_filter("Subtitles", &["srt", "ass", "ssa", "vtt", "sub"])
            .pick_file();
        let Some(path) = file else { return };
        let source = path.to_string_lossy().into_owned();
        if let Err(e) = self.controller.add_subtitle_file(&source) {
            self.show_error(e.to_string());
        } else {
            self.show_osd("Subtitle attached");
        }
    }

    /// Select a playlist index, play it, and remember it as a recent.
    fn play_index_and_note(&mut self, index: usize) {
        let source = self
            .controller
            .playlist
            .items()
            .get(index)
            .map(|item| item.source.clone());
        if let Err(e) = self.controller.play_index(index) {
            self.show_error(e.to_string());
            return;
        }
        if let Some(source) = source {
            self.push_recent(source);
        }
    }

    /// Enqueue a source and play it. Note `enqueue` returns the item *id*,
    /// not the playlist position — the new item always sits at the end.
    fn enqueue_and_play_source(&mut self, source: String) {
        let _ = self.controller.enqueue(source.as_str());
        let index = self.controller.playlist.len() - 1;
        self.play_index_and_note(index);
    }

    fn enqueue_source(&mut self, play_now: bool) {
        let source = self.url_path.trim().to_string();
        if source.is_empty() {
            self.show_error("Enter a file path or URL first");
            return;
        }
        let _ = self.controller.enqueue(source);
        if play_now {
            let index = self.controller.playlist.len() - 1;
            self.play_index_and_note(index);
        } else {
            self.show_osd("Added to playlist");
        }
        self.url_path.clear();
        // The URL dialog itself is closed by the caller (it owns the local
        // `open` flag egui is holding).
    }

    fn enqueue_dropped(&mut self, dropped: &[egui::DroppedFile]) {
        let should_play = !self.controller.state.is_playing();
        let mut first_index: Option<usize> = None;
        let mut added = 0usize;
        for file in dropped {
            let Some(path) = &file.path else { continue };
            let source = path.to_string_lossy().into_owned();
            let _ = self.controller.enqueue(source.as_str());
            if first_index.is_none() {
                first_index = Some(self.controller.playlist.len() - 1);
            }
            added += 1;
        }
        if added == 0 {
            self.show_error("Dropped items had no usable file path");
            return;
        }
        if should_play {
            if let Some(index) = first_index {
                self.play_index_and_note(index);
            }
        } else {
            self.show_osd(format!("Added {added} item(s)"));
        }
    }

    /// Recreate the backend after the hardware-acceleration preference flips.
    fn recreate_backend(&mut self) {
        let (backend, kind, _) = create_best_backend(self.hw_accel);
        self.controller.set_backend(backend);
        if kind != self.backend_kind && kind == BackendKind::Stub {
            self.show_error(
                "libvlc unavailable — staying on the demo backend. \
                 See Help for runtime detection details.",
            );
        }
        self.backend_kind = kind;
        self.save_settings_now();
        if kind == BackendKind::LibVlc && self.controller.playlist.current_index().is_some() {
            if let Err(e) = self.controller.load_current() {
                self.show_error(e.to_string());
            }
        }
    }

    fn cycle_audio_track(&mut self) {
        let tracks = self.controller.tracks().clone();
        if tracks.audio.is_empty() {
            self.show_error("No audio tracks available");
            return;
        }
        let ids: Vec<u32> = tracks.audio.iter().map(|t| t.id).collect();
        let next = cycle_id(&ids, tracks.selected_audio);
        if let Err(e) = self.controller.set_audio_track(next) {
            self.show_error(e.to_string());
        }
    }

    fn cycle_subtitle_track(&mut self) {
        let tracks = self.controller.tracks().clone();
        if tracks.subtitle.is_empty() {
            let _ = self.controller.set_subtitle_track(None);
            return;
        }
        let ids: Vec<u32> = tracks.subtitle.iter().map(|t| t.id).collect();
        let candidates: Vec<Option<u32>> =
            std::iter::once(None).chain(ids.into_iter().map(Some)).collect();
        let position = tracks
            .selected_subtitle
            .and_then(|current| candidates.iter().position(|cand| *cand == Some(current)))
            .map(|p| (p + 1) % candidates.len())
            .unwrap_or(0);
        if let Err(e) = self.controller.set_subtitle_track(candidates[position]) {
            self.show_error(e.to_string());
        }
    }

    // -----------------------------------------------------------------------
    // Input handling (keyboard, drag & drop, hover-to-hide bookkeeping)
    // -----------------------------------------------------------------------

    fn handle_input(&mut self, ctx: &egui::Context) {
        // Drag & drop (OS level).
        let dropped: Vec<egui::DroppedFile> = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            self.enqueue_dropped(&dropped);
        }

        // Pointer activity for hover-to-hide.
        let pointer_activity = ctx.input(|i| {
            i.raw.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }
                )
            })
        });
        if pointer_activity {
            self.last_activity = Instant::now();
        }

        // Keyboard shortcuts (skip while a text field has focus).
        if !ctx.wants_keyboard_input() {
            self.handle_shortcuts(ctx);
        }

        // Controls visibility (hover-to-hide, unless pinned).
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let screen = ctx.screen_rect();
        let hovering_transport_zone = pointer
            .map(|p| {
                let in_zone = p.y > screen.bottom() - TRANSPORT_ZONE_PX;
                let over_bar = self
                    .last_transport_rect
                    .map(|r| r.expand(24.0).contains(p))
                    .unwrap_or(false);
                in_zone || over_bar
            })
            .unwrap_or(false);

        let overlays_open = self.show_playlist
            || self.show_equalizer
            || self.show_help
            || self.show_url;
        let recent_error = self
            .last_error
            .as_ref()
            .map(|(_, at)| at.elapsed() < ERROR_LIFETIME)
            .unwrap_or(false);
        let target = if !self.controller.state.is_playing()
            || self.controls_pinned
            || hovering_transport_zone
            || overlays_open
            || recent_error
            || self.last_activity.elapsed() < AUTO_HIDE_AFTER
        {
            1.0
        } else {
            0.0
        };
        // Simple per-frame easing toward the target.
        self.controls_alpha += (target - self.controls_alpha) * 0.35;
        if self.controls_alpha < 0.02 {
            self.controls_alpha = 0.0;
        }

        // Expire the OSD.
        if let Some((_, at)) = self.osd.as_ref() {
            if at.elapsed() >= OSD_LIFETIME {
                self.osd = None;
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let keys: Vec<(egui::Key, bool)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed, .. } => Some((*key, *pressed)),
                    _ => None,
                })
                .collect()
        });
        let shift = ctx.input(|i| i.modifiers.shift);
        let ctrl = ctx.input(|i| i.modifiers.ctrl);

        for (key, pressed) in keys {
            if !pressed {
                continue;
            }
            match key {
                egui::Key::Space => {
                    if let Err(e) = self.controller.toggle_play() {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::Escape => {
                    if self.fullscreen {
                        self.toggle_fullscreen(ctx);
                    } else {
                        self.show_help = false;
                        self.show_equalizer = false;
                        self.show_url = false;
                    }
                }
                egui::Key::F => self.toggle_fullscreen(ctx),
                egui::Key::ArrowLeft => {
                    let seconds: i64 = if ctrl {
                        60
                    } else if shift {
                        3
                    } else {
                        10
                    };
                    self.seek_nudge(-seconds);
                }
                egui::Key::ArrowRight => {
                    let seconds: i64 = if ctrl {
                        60
                    } else if shift {
                        3
                    } else {
                        10
                    };
                    self.seek_nudge(seconds);
                }
                egui::Key::ArrowUp => self.nudge_volume(0.05),
                egui::Key::ArrowDown => self.nudge_volume(-0.05),
                egui::Key::M => {
                    if let Err(e) = self.controller.toggle_mute() {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::S => {
                    if let Err(e) = self.controller.stop() {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::N => {
                    if let Err(e) = self.controller.play_next() {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::P => {
                    if let Err(e) = self.controller.play_prev() {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::L => self.cycle_loop(),
                egui::Key::R => self.toggle_shuffle_ui(),
                egui::Key::B => self.cycle_audio_track(),
                egui::Key::V => self.cycle_subtitle_track(),
                egui::Key::E => self.show_equalizer = !self.show_equalizer,
                egui::Key::O => self.open_files_dialog(),
                egui::Key::I => self.show_url = !self.show_url,
                egui::Key::F1 => self.show_help = !self.show_help,
                _ => {}
            }
        }
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn draw_panels(&mut self, ctx: &egui::Context) {
        self.draw_left_rail(ctx);
        self.draw_top_bar(ctx);
        if self.show_playlist {
            self.draw_playlist_drawer(ctx);
        }
    }

    fn draw_left_rail(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("rail")
            .exact_width(64.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(0x11, 0x13, 0x18)))
            .show(ctx, |ui| {
                ui.add_space(14.0);

                // Logo tile.
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, egui::Rounding::same(12.0), ACCENT);
                Icon::Play.draw(painter, rect.shrink(11.0), egui::Color32::BLACK);

                ui.add_space(14.0);
                if icon_button(
                    ui,
                    Icon::Folder,
                    "Open files… (O)",
                    egui::vec2(44.0, 40.0),
                    false,
                )
                .clicked()
                {
                    self.open_files_dialog();
                }
                ui.add_space(4.0);
                if icon_button(
                    ui,
                    Icon::Globe,
                    "Open URL or path (I)",
                    egui::vec2(44.0, 40.0),
                    self.show_url,
                )
                .clicked()
                {
                    self.show_url = !self.show_url;
                }
                ui.add_space(4.0);
                if icon_button(
                    ui,
                    Icon::Menu,
                    "Playlist",
                    egui::vec2(44.0, 40.0),
                    self.show_playlist,
                )
                .clicked()
                {
                    self.show_playlist = !self.show_playlist;
                }
                ui.add_space(4.0);
                if icon_button(
                    ui,
                    Icon::Sliders,
                    "Equalizer (E)",
                    egui::vec2(44.0, 40.0),
                    self.show_equalizer,
                )
                .clicked()
                {
                    self.show_equalizer = !self.show_equalizer;
                }
                ui.add_space(4.0);
                if icon_button(
                    ui,
                    Icon::Info,
                    "Help & settings (F1)",
                    egui::vec2(44.0, 40.0),
                    self.show_help,
                )
                .clicked()
                {
                    self.show_help = !self.show_help;
                }
            });
    }

    fn draw_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let title = self.controller.state.title.clone();
                let label = if title.is_empty() {
                    "VLC-Rust Modern".to_string()
                } else {
                    title
                };
                ui.strong(label);

                let (badge, color) = match self.backend_kind {
                    BackendKind::LibVlc => ("libvlc", ACCENT),
                    BackendKind::Stub => ("demo (stub)", egui::Color32::from_rgb(0x6b, 0xb0, 0xf0)),
                };
                let hint = if self.backend_kind == BackendKind::Stub {
                    "Simulated playback — files do not decode.\nBuild with \
                     --features libvlc for real playback."
                } else {
                    "Real playback through libvlc (runtime loaded)."
                };
                let badge = egui::RichText::new(format!(" {badge} "))
                    .small()
                    .color(color);
                ui.add(
                    egui::Button::new(badge)
                        .fill(egui::Color32::from_black_alpha(60))
                        .rounding(egui::Rounding::same(6.0)),
                )
                .on_hover_text(hint);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        Icon::Fullscreen,
                        "Fullscreen (F)",
                        egui::vec2(34.0, 28.0),
                        self.fullscreen,
                    )
                    .clicked()
                    {
                        self.toggle_fullscreen(ui.ctx());
                    }
                });
            });
            ui.add_space(4.0);
        });
    }

    fn draw_playlist_drawer(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("playlist_drawer")
            .resizable(true)
            .default_width(320.0)
            .min_width(240.0)
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.strong("Playlist");
                    ui.label(
                        egui::RichText::new(format!("({})", self.controller.playlist.len()))
                            .weak(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(
                            ui,
                            Icon::Plus,
                            "Add files…",
                            egui::vec2(28.0, 24.0),
                            false,
                        )
                        .clicked()
                        {
                            self.open_files_dialog();
                        }
                        if icon_button(
                            ui,
                            Icon::Globe,
                            "Add URL or path",
                            egui::vec2(28.0, 24.0),
                            false,
                        )
                        .clicked()
                        {
                            self.show_url = true;
                        }
                        if icon_button(
                            ui,
                            Icon::Close,
                            "Clear playlist",
                            egui::vec2(28.0, 24.0),
                            false,
                        )
                        .clicked()
                        {
                            self.controller.playlist.clear();
                        }
                    });
                });
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.playlist_filter)
                        .hint_text("Filter playlist…")
                        .desired_width(f32::INFINITY),
                );
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    let filter = self.playlist_filter.trim().to_lowercase();
                    let current = self.controller.playlist.current_index();
                    let items: Vec<(usize, String, String, Option<std::time::Duration>)> = self
                        .controller
                        .playlist
                        .items()
                        .iter()
                        .enumerate()
                        .filter(|(_, item)| {
                            filter.is_empty() || item.title.to_lowercase().contains(&filter)
                        })
                        .map(|(index, item)| {
                            (index, item.title.clone(), item.source.clone(), item.duration)
                        })
                        .collect();

                    if items.is_empty() {
                        ui.label(if filter.is_empty() {
                            "Playlist is empty."
                        } else {
                            "No items match the filter."
                        });
                        ui.label("Drag & drop files here, or press O to open files.");
                        return;
                    }

                    for (index, title, source, duration) in items {
                        let is_current = current == Some(index);
                        let marker = if is_current { "▶ " } else { "" };
                        ui.horizontal(|ui| {
                            let width = ui.available_width() - 84.0;
                            let btn = egui::Button::new(
                                egui::RichText::new(format!("{marker}{title}")).size(13.0),
                            )
                            .fill(if is_current {
                                ACCENT_BG
                            } else {
                                egui::Color32::TRANSPARENT
                            })
                            .rounding(egui::Rounding::same(6.0));
                            if ui
                                .add_sized([width, 24.0], btn)
                                .on_hover_text(source.as_str())
                                .clicked()
                            {
                                self.play_index_and_note(index);
                            }
                            if let Some(duration) = duration {
                                ui.label(
                                    egui::RichText::new(fmt_time(duration))
                                        .small()
                                        .weak()
                                        .monospace(),
                                );
                            }
                            if icon_button(
                                ui,
                                Icon::Close,
                                "Remove",
                                egui::vec2(22.0, 20.0),
                                false,
                            )
                            .clicked()
                            {
                                self.controller.playlist.remove(index);
                            }
                        });
                    }
                });

                ui.separator();
                ui.strong("Bookmarks");
                egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                    let bookmarks: Vec<_> = self.controller.bookmarks().to_vec();
                    if bookmarks.is_empty() {
                        ui.label("No bookmarks yet.");
                    }
                    for bookmark in bookmarks {
                        ui.horizontal(|ui| {
                            let label = format!(
                                "{} @ {}",
                                bookmark.label,
                                fmt_time(bookmark.position)
                            );
                            if ui
                                .add(
                                    egui::Button::new(egui::RichText::new(label).size(12.0))
                                        .fill(egui::Color32::TRANSPARENT),
                                )
                                .clicked()
                            {
                                let id = bookmark.id;
                                if let Err(e) = self.controller.goto_bookmark(id) {
                                    self.show_error(e.to_string());
                                }
                            }
                            if icon_button(
                                ui,
                                Icon::Close,
                                "Delete bookmark",
                                egui::vec2(22.0, 20.0),
                                false,
                            )
                            .clicked()
                            {
                                self.controller.remove_bookmark(bookmark.id);
                            }
                        });
                    }
                });
                if ui.button("＋ Bookmark this position").clicked() {
                    let _ = self.controller.add_bookmark("Bookmark");
                    self.show_osd("Bookmark saved");
                }
                ui.add_space(8.0);
            });
    }

    fn draw_central(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(SURFACE))
            .show(ctx, |ui| {
                let state = self.controller.state.state;
                let title = self.controller.state.title.clone();

                if state == PlaybackState::Idle && self.controller.playlist.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(60.0);
                            ui.label(
                                egui::RichText::new("Drop media here to begin")
                                    .size(26.0)
                                    .weak(),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                egui::RichText::new(
                                    "Drag & drop files, press O to open files, or I for a URL.",
                                )
                                .weak(),
                            );
                            ui.add_space(10.0);
                            if self.backend_kind == BackendKind::Stub
                                && ui
                                    .button("▶ Load simulated demo")
                                    .on_hover_text(
                                        "The stub backend simulates 2 minutes of playback",
                                    )
                                    .clicked()
                                {
                                    self.enqueue_and_play_source(
                                        "Sintel Trailer (simulated).mp4".to_string(),
                                    );
                                }
                        });
                    });
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        // "Video surface" placeholder.
                        let size = egui::vec2(ui.available_width() - 60.0, 260.0);
                        let (rect, response) =
                            ui.allocate_exact_size(size, egui::Sense::click());
                        let painter = ui.painter();
                        painter.rect_filled(
                            rect,
                            egui::Rounding::same(14.0),
                            egui::Color32::from_black_alpha(220),
                        );
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            if title.is_empty() { "No media" } else { &title },
                            egui::FontId::proportional(22.0),
                            egui::Color32::from_white_alpha(230),
                        );
                        let sub = format!(
                            "{}  ·  {}  ·  {:.0}%",
                            state,
                            fmt_time(self.controller.state.position),
                            self.controller.state.progress() * 100.0,
                        );
                        painter.text(
                            egui::pos2(rect.center().x, rect.bottom() - 24.0),
                            egui::Align2::CENTER_CENTER,
                            sub,
                            egui::FontId::proportional(13.0),
                            egui::Color32::from_white_alpha(140),
                        );

                        // Click to pause / double-click to fullscreen (modern
                        // player behaviour).
                        if response.double_clicked() {
                            self.toggle_fullscreen(ui.ctx());
                        } else if response.clicked() {
                            if let Err(e) = self.controller.toggle_play() {
                                self.show_error(e.to_string());
                            }
                        }

                        // Big play overlay while paused.
                        if !self.controller.state.is_playing() {
                            let center = rect.center();
                            let radius = 52.0;
                            painter.circle_filled(
                                center,
                                radius,
                                egui::Color32::from_black_alpha(130),
                            );
                            let icon_rect = egui::Rect::from_center_size(
                                center,
                                egui::vec2(radius, radius),
                            );
                            Icon::Play.draw(painter, icon_rect, TEXT);
                        }

                        if self.backend_kind == BackendKind::Stub {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(concat!(
                                    "Demo mode: playback is simulated.\n",
                                    "Build with --features libvlc to render real video."
                                ))
                                .small()
                                .weak(),
                            );
                        }
                    });
                }

                // Drag-and-drop overlay highlight.
                let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
                if hovering {
                    let screen = ctx.screen_rect();
                    let painter = ui.painter();
                    painter.rect_filled(
                        screen.shrink(10.0),
                        egui::Rounding::same(10.0),
                        egui::Color32::from_rgba_premultiplied(230, 140, 7, 24),
                    );
                    painter.rect_stroke(
                        screen.shrink(10.0),
                        egui::Rounding::same(10.0),
                        egui::Stroke::new(2.0_f32, ACCENT),
                    );
                    painter.text(
                        egui::pos2(screen.center().x, screen.top() + 40.0),
                        egui::Align2::CENTER_CENTER,
                        "Add to playlist",
                        egui::FontId::proportional(20.0),
                        ACCENT,
                    );
                }

                // On-screen display (seek / volume / speed feedback).
                if let Some((text, at)) = self.osd.as_ref() {
                    let t = at.elapsed().as_secs_f32() / OSD_LIFETIME.as_secs_f32();
                    let alpha = (1.0 - t).clamp(0.0, 1.0);
                    let screen = ctx.screen_rect();
                    let center = egui::pos2(screen.center().x, screen.bottom() - 150.0);
                    let box_rect =
                        egui::Rect::from_center_size(center, egui::vec2(170.0, 46.0));
                    let painter = ui.painter();
                    painter.rect_filled(
                        box_rect,
                        egui::Rounding::same(10.0),
                        egui::Color32::from_black_alpha((170.0 * alpha) as u8),
                    );
                    painter.text(
                        center,
                        egui::Align2::CENTER_CENTER,
                        text.as_str(),
                        egui::FontId::proportional(18.0),
                        egui::Color32::from_white_alpha((235.0 * alpha) as u8),
                    );
                }
            });
    }

    fn draw_transport(&mut self, ctx: &egui::Context) {
        if self.controls_alpha <= 0.0 {
            self.last_transport_rect = None;
            return;
        }
        let bg = egui::Color32::from_black_alpha((195.0 * self.controls_alpha) as u8);

        let area = egui::Area::new(egui::Id::new("transport_bar"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -12.0])
            .order(egui::Order::Foreground)
            .movable(false)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(bg)
                    .rounding(egui::Rounding::same(16.0))
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0))
                    .show(ui, |ui| {
                        // Row 1: scrub bar with time labels.
                        ui.horizontal(|ui| {
                            let duration = self.controller.state.duration;
                            let fraction = self
                                .scrub_preview
                                .unwrap_or_else(|| self.controller.state.progress());
                            let shown_pos = self
                                .scrub_preview
                                .map(|f| Duration::from_secs_f32(duration.as_secs_f32() * f))
                                .unwrap_or(self.controller.state.position);
                            ui.label(
                                egui::RichText::new(fmt_time(shown_pos))
                                    .small()
                                    .monospace(),
                            );
                            let width = ui.available_width() - 70.0;
                            self.scrub_bar(ui, width, fraction);
                            ui.label(
                                egui::RichText::new(fmt_time(duration))
                                    .small()
                                    .weak()
                                    .monospace(),
                            );
                        });
                        ui.add_space(4.0);
                        // Row 2: transport controls.
                        ui.horizontal(|ui| {
                            let playing = self.controller.state.is_playing();

                            if icon_button(ui, Icon::Prev, "Previous (P)", BTN_SIZE, false)
                                .clicked()
                            {
                                if let Err(e) = self.controller.play_prev() {
                                    self.show_error(e.to_string());
                                }
                            }
                            let play_resp = icon_button(
                                ui,
                                if playing { Icon::Pause } else { Icon::Play },
                                "Play / pause (Space)",
                                PLAY_SIZE,
                                playing,
                            );
                            if play_resp.clicked() {
                                if let Err(e) = self.controller.toggle_play() {
                                    self.show_error(e.to_string());
                                }
                            }
                            if icon_button(ui, Icon::Next, "Next (N)", BTN_SIZE, false)
                                .clicked()
                            {
                                if let Err(e) = self.controller.play_next() {
                                    self.show_error(e.to_string());
                                }
                            }
                            if icon_button(ui, Icon::Stop, "Stop (S)", BTN_SIZE, false)
                                .clicked()
                            {
                                if let Err(e) = self.controller.stop() {
                                    self.show_error(e.to_string());
                                }
                            }

                            ui.separator();

                            let muted = self.controller.state.muted;
                            if icon_button(
                                ui,
                                if muted {
                                    Icon::VolumeMute
                                } else {
                                    Icon::VolumeHigh
                                },
                                "Mute (M)",
                                BTN_SIZE,
                                muted,
                            )
                            .clicked()
                            {
                                if let Err(e) = self.controller.toggle_mute() {
                                    self.show_error(e.to_string());
                                }
                            }
                            let mut vol = self.controller.state.volume;
                            let slider = egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false);
                            if ui
                                .add_sized([110.0, 20.0], slider)
                                .on_hover_text("Volume (↑/↓)")
                                .changed()
                            {
                                if let Err(e) = self.controller.set_volume(vol) {
                                    self.show_error(e.to_string());
                                }
                                self.save_settings_soon();
                            }

                            ui.separator();

                            // Speed.
                            let speed_label = format!("{:.2}× ▾", self.controller.state.rate);
                            ui.menu_button(speed_label, |ui| {
                                for rate in [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0] {
                                    let is_current = (self.controller.state.rate - rate).abs()
                                        < f32::EPSILON;
                                    if ui
                                        .selectable_label(
                                            is_current,
                                            format!("{rate:.2}×"),
                                        )
                                        .clicked()
                                    {
                                        if let Err(e) = self.controller.set_rate(rate) {
                                            self.show_error(e.to_string());
                                        }
                                        self.show_osd(format!("Speed {rate:.2}×"));
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Playback speed");

                            // A-B loop.
                            let (a_label, a_active, b_label, b_active) = {
                                let ab = &self.controller.state.ab_loop;
                                (
                                    ab.a.map(|a| format!("A {}", fmt_time(a)))
                                        .unwrap_or_else(|| "A".to_string()),
                                    ab.a.is_some(),
                                    ab.b.map(|b| format!("B {}", fmt_time(b)))
                                        .unwrap_or_else(|| "B".to_string()),
                                    ab.b.is_some(),
                                )
                            };
                            if ui
                                .add(ab_button(a_label.as_str(), a_active))
                                .on_hover_text("Set loop point A at the current position")
                                .clicked()
                            {
                                if let Err(e) = self.controller.mark_loop_a() {
                                    self.show_error(e.to_string());
                                } else {
                                    self.show_osd("Loop point A set");
                                }
                            }
                            if ui
                                .add(ab_button(b_label.as_str(), b_active))
                                .on_hover_text("Set loop point B at the current position")
                                .clicked()
                            {
                                if let Err(e) = self.controller.mark_loop_b() {
                                    self.show_error(e.to_string());
                                } else {
                                    self.show_osd("Loop point B set");
                                }
                            }
                            if icon_button(
                                ui,
                                Icon::Close,
                                "Clear A-B loop",
                                egui::vec2(26.0, 24.0),
                                false,
                            )
                            .clicked()
                            {
                                if let Err(e) = self.controller.clear_loop() {
                                    self.show_error(e.to_string());
                                } else {
                                    self.show_osd("A-B loop cleared");
                                }
                            }

                            ui.separator();

                            // Track selectors.
                            self.draw_track_menus(ui);

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    Icon::Pin,
                                    if self.controls_pinned {
                                        "Unpin controls (auto-hide when idle)"
                                    } else {
                                        "Pin controls (never auto-hide)"
                                    },
                                    BTN_SIZE,
                                    self.controls_pinned,
                                )
                                .clicked()
                                {
                                    self.toggle_pin();
                                }
                                let looping = self.controller.state.loop_mode != LoopMode::Off;
                                let loop_resp = icon_button(
                                    ui,
                                    Icon::Loop,
                                    "Loop: Off / All / One (L)",
                                    BTN_SIZE,
                                    looping,
                                );
                                if loop_resp.clicked() {
                                    self.cycle_loop();
                                }
                                if self.controller.state.loop_mode == LoopMode::One {
                                    ui.painter().text(
                                        loop_resp.rect.right_top(),
                                        egui::Align2::CENTER_CENTER,
                                        "1",
                                        egui::FontId::proportional(10.0),
                                        ACCENT,
                                    );
                                }
                                let shuffling = self.controller.state.shuffle;
                                if icon_button(
                                    ui,
                                    Icon::Shuffle,
                                    "Shuffle (R)",
                                    BTN_SIZE,
                                    shuffling,
                                )
                                .clicked()
                                {
                                    self.toggle_shuffle_ui();
                                }
                            });
                        });
                    });
            });

        self.last_transport_rect = Some(area.response.rect);
    }

    fn scrub_bar(&mut self, ui: &mut egui::Ui, width: f32, fraction: f32) {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 16.0), egui::Sense::click_and_drag());
        let painter = ui.painter();

        painter.rect_filled(
            rect,
            egui::Rounding::same(8.0),
            egui::Color32::from_white_alpha(26),
        );
        let fill = egui::Rect::from_min_size(
            rect.left_bottom(),
            egui::vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
        );
        painter.rect_filled(fill, egui::Rounding::same(8.0), ACCENT);

        let pointer_fraction = |response: &egui::Response| {
            response
                .interact_pointer_pos()
                .map(|p| ((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0))
        };

        let mut tooltip = None;
        if response.hovered() || response.dragged() {
            if let Some(pointer) = response.interact_pointer_pos() {
                painter.circle_filled(
                    egui::pos2(pointer.x, rect.center().y),
                    8.0,
                    egui::Color32::WHITE,
                );
            }
            if let Some(f) = pointer_fraction(&response) {
                let duration = self.controller.state.duration;
                if !duration.is_zero() {
                    tooltip =
                        Some(fmt_time(Duration::from_secs_f32(duration.as_secs_f32() * f)));
                }
            }
        }

        if response.dragged() {
            if let Some(f) = pointer_fraction(&response) {
                self.scrub_preview = Some(f);
                if self.last_scrub_seek.elapsed() >= SCRUB_SEEK_INTERVAL {
                    let _ = self.controller.seek_fraction(f);
                    self.last_scrub_seek = Instant::now();
                }
            }
        }
        if response.drag_stopped() || response.clicked() {
            if let Some(f) = pointer_fraction(&response) {
                let _ = self.controller.seek_fraction(f);
                self.scrub_preview = None;
            }
        }

        let _ = response.on_hover_text(tooltip.unwrap_or_default());
    }

    fn draw_track_menus(&mut self, ui: &mut egui::Ui) {
        let tracks = self.controller.tracks().clone();

        let audio_label = format!("Audio · {}", tracks.audio_label());
        ui.menu_button(audio_label, |ui| {
            if tracks.audio.is_empty() {
                ui.label("No audio tracks detected");
                return;
            }
            for track in &tracks.audio {
                if ui
                    .selectable_label(track.selected, track.name.as_str())
                    .clicked()
                {
                    if let Err(e) = self.controller.set_audio_track(Some(track.id)) {
                        self.show_error(e.to_string());
                    }
                }
            }
        });

        let sub_label = format!("Subtitles · {}", tracks.subtitle_label());
        ui.menu_button(sub_label, |ui| {
            if ui
                .selectable_label(tracks.selected_subtitle.is_none(), "Disable")
                .clicked()
            {
                if let Err(e) = self.controller.set_subtitle_track(None) {
                    self.show_error(e.to_string());
                }
            }
            for track in &tracks.subtitle {
                if ui
                    .selectable_label(track.selected, track.name.as_str())
                    .clicked()
                {
                    if let Err(e) = self.controller.set_subtitle_track(Some(track.id)) {
                        self.show_error(e.to_string());
                    }
                }
            }
            ui.separator();
            if ui.button("Load external subtitle file…").clicked() {
                self.open_subtitle_dialog();
            }
        });
    }

    fn draw_windows(&mut self, ctx: &egui::Context) {
        self.draw_url_window(ctx);
        self.draw_equalizer_window(ctx);
        self.draw_help_window(ctx);
        self.draw_error_toast(ctx);
    }

    fn draw_url_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_url;
        let close = Cell::new(false);
        egui::Window::new("Open URL or path")
            .open(&mut open)
            .default_width(500.0)
            .show(ctx, |ui| {
                ui.label("File path or URL (http, https, rtsp, mms…):");
                let edit = egui::TextEdit::singleline(&mut self.url_path)
                    .hint_text("/path/to/media.mp4 or https://example.com/stream.m3u8")
                    .desired_width(460.0);
                ui.add(edit);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Play now").clicked() {
                        self.enqueue_source(true);
                        close.set(true);
                    }
                    if ui.button("Add to playlist").clicked() {
                        self.enqueue_source(false);
                        close.set(true);
                    }
                    if ui.button("Cancel").clicked() {
                        self.url_path.clear();
                        close.set(true);
                    }
                });

                if !self.recents.is_empty() {
                    ui.add_space(8.0);
                    ui.strong("Recent");
                    let recents = self.recents.clone();
                    egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                        for recent in recents {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(recent.as_str()).size(12.5),
                                    )
                                    .fill(egui::Color32::TRANSPARENT),
                                )
                                .on_hover_text(recent.as_str())
                                .clicked()
                            {
                                self.enqueue_and_play_source(recent);
                                close.set(true);
                            }
                        }
                    });
                }
            });
        self.show_url = open && !close.get();
    }

    fn draw_equalizer_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_equalizer;
        egui::Window::new("Equalizer")
            .open(&mut open)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.eq_enabled, "Enable");
                    let presets = EqualizerPreset::all();
                    let current = self
                        .controller
                        .state
                        .equalizer
                        .clone()
                        .unwrap_or_else(|| "Off".to_string());
                    egui::ComboBox::from_id_source("eq_preset")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            let _ = ui.selectable_label(!self.eq_enabled, "Off");
                            for preset in &presets {
                                let is_current = self.eq_enabled
                                    && self.controller.state.equalizer.as_deref()
                                        == Some(preset.name.as_str());
                                if ui
                                    .selectable_label(is_current, preset.name.as_str())
                                    .clicked()
                                {
                                    self.eq_enabled = true;
                                    for (i, band) in preset.bands.iter().enumerate() {
                                        if i < 10 {
                                            self.eq_sliders[i] = band.gain_db;
                                        }
                                    }
                                    if let Err(e) = self.controller.set_equalizer(Some(preset)) {
                                        self.show_error(e.to_string());
                                    }
                                    self.last_eq = self.eq_sliders;
                                    self.last_eq_enabled = self.eq_enabled;
                                }
                            }
                        });
                    if ui.button("Flat").clicked() {
                        self.eq_sliders = [0.0; 10];
                    }
                });
                ui.add_space(8.0);

                if !self.eq_enabled {
                    ui.set_enabled(false);
                }

                ui.horizontal(|ui| {
                    for (index, freq) in player_core::BAND_FREQUENCIES.iter().enumerate() {
                        ui.vertical(|ui| {
                            let slider =
                                egui::Slider::new(&mut self.eq_sliders[index], -20.0..=20.0)
                                    .vertical()
                                    .show_value(false);
                            ui.add_sized([26.0, 120.0], slider);
                            ui.label(egui::RichText::new(fmt_freq(*freq)).small().weak());
                        });
                        if index < 9 {
                            ui.separator();
                        }
                    }
                });

                // Push slider changes to the backend.
                if self.eq_sliders != self.last_eq || self.eq_enabled != self.last_eq_enabled {
                    let result = if self.eq_enabled {
                        let preset = EqualizerPreset::from_gains("Custom", self.eq_sliders);
                        self.controller.set_equalizer(Some(&preset))
                    } else {
                        self.controller.set_equalizer(None)
                    };
                    if let Err(e) = result {
                        self.show_error(e.to_string());
                    }
                    self.last_eq = self.eq_sliders;
                    self.last_eq_enabled = self.eq_enabled;
                }
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("10-band equalizer, ±20 dB — mirrors VLC's graphic EQ.")
                        .small()
                        .weak(),
                );
            });
        self.show_equalizer = open;
    }

    fn draw_help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        egui::Window::new("Help & Settings")
            .open(&mut open)
            .default_width(540.0)
            .show(ctx, |ui| {
                ui.strong("Mouse");
                ui.separator();
                for (combo, action) in [
                    ("Click video", "Play / pause"),
                    ("Double-click video", "Fullscreen"),
                    ("Drag & drop", "Add files to the playlist"),
                    ("Scrub bar", "Click or drag to seek (hover shows the time)"),
                ] {
                    ui.horizontal(|ui| {
                        ui.monospace(combo);
                        ui.label(action);
                    });
                }

                ui.add_space(8.0);
                ui.strong("Keyboard shortcuts (VLC-style)");
                ui.separator();
                for (combo, action) in [
                    ("Space", "Play / pause"),
                    ("S", "Stop"),
                    ("F", "Fullscreen"),
                    ("← / →", "Seek −10 s / +10 s (Shift: 3 s, Ctrl: 60 s)"),
                    ("↑ / ↓", "Volume"),
                    ("M", "Mute"),
                    ("N / P", "Next / previous"),
                    ("L", "Loop: Off → All → One"),
                    ("R", "Shuffle"),
                    ("B", "Cycle audio track"),
                    ("V", "Cycle subtitles (cycle includes Off)"),
                    ("E", "Equalizer"),
                    ("O", "Open files (native dialog)"),
                    ("I", "Open URL or path"),
                    ("F1", "This help"),
                ] {
                    ui.horizontal(|ui| {
                        ui.monospace(combo);
                        ui.label(action);
                    });
                }

                ui.add_space(8.0);
                ui.strong("Settings");
                ui.separator();
                if ui
                    .checkbox(&mut self.hw_accel, "Hardware-accelerated decoding")
                    .changed()
                {
                    self.recreate_backend();
                }
                ui.label(
                    egui::RichText::new(
                        "Toggling recreates the libvlc backend (playback restarts).",
                    )
                    .small()
                    .weak(),
                );
                let caps = self.controller.backend_caps();
                ui.label(format!(
                    "Backend: {} — caps: video={} seek={} rate={} volume={} equalizer={}",
                    self.controller.backend_name().unwrap_or("<none>"),
                    caps.video,
                    caps.seek,
                    caps.rate,
                    caps.volume,
                    caps.equalizer,
                ));
                ui.label(format!(
                    "VLC-Rust Modern v{} — settings persist in %APPDATA%.",
                    player_core::VERSION
                ));

                if let Some(diag) = &self.libvlc_diagnostics {
                    ui.add_space(8.0);
                    ui.strong("libvlc runtime detection");
                    ui.separator();
                    ui.monospace(diag.as_str());
                }
            });
        self.show_help = open;
    }

    fn draw_error_toast(&mut self, ctx: &egui::Context) {
        let expired = self
            .last_error
            .as_ref()
            .map(|(_, at)| at.elapsed() >= ERROR_LIFETIME)
            .unwrap_or(true);
        if expired {
            self.last_error = None;
            return;
        }
        if let Some((message, _)) = self.last_error.as_ref() {
            let area = egui::Area::new(egui::Id::new("error_toast"))
                .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -120.0])
                .order(egui::Order::Foreground)
                .movable(false)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_premultiplied(90, 20, 20, 225))
                        .rounding(egui::Rounding::same(8.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(message.as_str())
                                        .color(egui::Color32::from_rgb(255, 190, 190)),
                                );
                                ui.add_space(8.0);
                            });
                        });
                });
            let _ = area.response;
        }
    }

    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let title = self.controller.state.title.clone();
        if !title.is_empty() && title != self.last_title_sent {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
                "{title} — VLC-Rust Modern"
            )));
        }
        self.last_title_sent = title;
    }
}

impl eframe::App for VlcApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_input(ctx);
        self.controller.tick();
        self.sync_window_title(ctx);

        // Flush throttled settings writes.
        if let Some(at) = self.settings_dirty_at {
            if at.elapsed() >= SETTINGS_FLUSH_AFTER {
                self.save_settings_now();
                self.settings_dirty_at = None;
            }
        }

        self.draw_panels(ctx);
        self.draw_central(ctx);
        self.draw_transport(ctx);
        self.draw_windows(ctx);

        // Drive smooth UI at ~60 FPS while playing, fading, scrubbing or
        // showing an OSD; let egui idle (near-zero CPU) otherwise.
        let busy = self.controller.state.is_playing()
            || self.scrub_preview.is_some()
            || self.controls_alpha > 0.0 && self.controls_alpha < 0.98
            || self.osd.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const BTN_SIZE: egui::Vec2 = egui::vec2(36.0, 30.0);
const PLAY_SIZE: egui::Vec2 = egui::vec2(46.0, 34.0);

/// Square vector-icon button with hover background and active accent.
fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    size: egui::Vec2,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter();
    let rounding = egui::Rounding::same(8.0);
    if active {
        painter.rect_filled(rect, rounding, ACCENT_BG);
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, HOVER_BG);
    }
    let color = if active {
        ACCENT
    } else if response.hovered() {
        TEXT
    } else {
        TEXT_DIM
    };
    icon.draw(painter, rect.shrink(size.y * 0.16), color);
    response.on_hover_text(tooltip)
}

fn ab_button(label: &str, active: bool) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).size(12.0))
        .fill(if active {
            ACCENT_BG
        } else {
            egui::Color32::TRANSPARENT
        })
        .rounding(egui::Rounding::same(6.0))
}

/// Cycle to the next id after `current` (wrapping; starts at the first id
/// when `current` is not in the list).
fn cycle_id(ids: &[u32], current: Option<u32>) -> Option<u32> {
    if ids.is_empty() {
        return None;
    }
    let position = current
        .and_then(|c| ids.iter().position(|id| *id == c))
        .map(|p| (p + 1) % ids.len())
        .unwrap_or(0);
    Some(ids[position])
}

/// `mm:ss`, or `h:mm:ss` beyond one hour.
fn fmt_time(d: std::time::Duration) -> String {
    let total = d.as_secs();
    let s = total % 60;
    let m = (total / 60) % 60;
    let h = total / 3600;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn fmt_freq(hz: f32) -> String {
    if hz < 1000.0 {
        format!("{hz:.0} Hz")
    } else {
        format!("{:.1} kHz", hz / 1000.0)
    }
}

/// Apply the modern dark theme (panels, windows, widgets, spacing).
fn apply_modern_theme(style: &mut egui::Style) {
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = egui::Color32::from_rgb(0x14, 0x16, 0x1c);
    style.visuals.window_fill = egui::Color32::from_rgb(0x1a, 0x1d, 0x26);
    style.visuals.faint_bg_color = egui::Color32::from_rgb(0x1e, 0x21, 0x2a);
    style.visuals.extreme_bg_color = egui::Color32::from_rgb(0x0a, 0x0b, 0x0e);
    style.visuals.window_stroke =
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x2c, 0x30, 0x3c));
    style.visuals.selection.bg_fill = ACCENT_BG;
    style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, ACCENT);
    for widget in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
    ] {
        widget.rounding = egui::Rounding::same(8.0);
    }
    style.visuals.widgets.inactive.weak_bg_fill =
        egui::Color32::from_rgb(0x22, 0x25, 0x30);
    style.visuals.widgets.hovered.weak_bg_fill =
        egui::Color32::from_rgb(0x2a, 0x2e, 0x3a);
    style.visuals.widgets.active.bg_fill = ACCENT;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
}

/// Create the best available backend: real libvlc when the feature is
/// compiled in and the runtime can be found; the stub demo backend otherwise.
/// Returns the backend, its kind, and (on libvlc failure) diagnostics for the
/// Help window.
fn create_best_backend(hw_accel: bool) -> (BoxedBackend, BackendKind, Option<String>) {
    #[cfg(feature = "libvlc")]
    {
        match backend_libvlc::create_backend_with_hw_accel(hw_accel) {
            Ok(backend) => return (backend, BackendKind::LibVlc, None),
            Err(err) => {
                eprintln!("libvlc unavailable, falling back to the stub backend:\n{err}");
                return (
                    Box::new(backend_stub::StubBackend::new()) as BoxedBackend,
                    BackendKind::Stub,
                    Some(err.to_string()),
                );
            }
        }
    }

    #[cfg(not(feature = "libvlc"))]
    {
        let _ = hw_accel;
        (
            Box::new(backend_stub::StubBackend::new()) as BoxedBackend,
            BackendKind::Stub,
            None,
        )
    }
}
