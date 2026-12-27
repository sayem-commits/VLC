//! The main application: wires [`PlayerController`] to the egui UI.
//!
//! UI structure:
//!
//! * top strip — title, backend badge, quick actions (open / EQ / help / playlist)
//! * right drawer — playlist + bookmarks (chapter list)
//! * central surface — "video area" placeholder (libvlc renders video in its
//!   own window; the UI is the remote control), drag-and-drop target
//! * floating translucent bottom transport bar — hover-to-hide, scrubbing,
//!   transport buttons, volume, speed, A-B loop, track selectors
//!
//! All keyboard shortcuts mirror VLC conventions (see `show_help`).

use std::time::{Duration, Instant};

use eframe::egui;
use player_core::{BoxedBackend, EqualizerPreset, LoopMode, PlaybackState, PlayerController};

/// Seconds without pointer activity before the transport bar hides (while playing).
const AUTO_HIDE_AFTER: Duration = Duration::from_secs(2);
/// Distance from the window bottom that counts as "hovering the transport zone".
const TRANSPORT_ZONE_PX: f32 = 150.0;
/// Min interval between live seeks while dragging the scrub bar.
const SCRUB_SEEK_INTERVAL: Duration = Duration::from_millis(120);

const BAR_BG_ALPHA: u8 = 175;
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0xE6, 0x8C, 0x07);
const SURFACE: egui::Color32 = egui::Color32::from_rgb(16, 16, 20);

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

    // UI toggles
    show_playlist: bool,
    show_equalizer: bool,
    show_help: bool,
    show_open: bool,
    open_subtitle_mode: bool,
    open_path: String,

    // Equalizer working copy (10 bands, dB)
    eq_sliders: [f32; 10],
    eq_enabled: bool,
    last_eq: [f32; 10],
    last_eq_enabled: bool,

    // Hover-to-hide controls
    last_activity: Instant,
    controls_alpha: f32,
    last_transport_rect: Option<egui::Rect>,

    // Scrubbing
    scrub_preview: Option<f32>,
    last_scrub_seek: Instant,

    // Misc
    fullscreen: bool,
    last_error: Option<(String, Instant)>,
    last_title_sent: String,
}

impl VlcApp {
    /// Build the app: pick the best available backend and initialise UI state.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let hw_accel = true;
        let (backend, kind, diagnostics) = create_best_backend(hw_accel);

        let mut controller = PlayerController::new();
        controller.set_backend(backend);

        Self {
            controller,
            backend_kind: kind,
            hw_accel,
            libvlc_diagnostics: diagnostics,
            show_playlist: false,
            show_equalizer: false,
            show_help: false,
            show_open: false,
            open_subtitle_mode: false,
            open_path: String::new(),
            eq_sliders: [0.0; 10],
            eq_enabled: false,
            last_eq: [0.0; 10],
            last_eq_enabled: false,
            last_activity: Instant::now(),
            controls_alpha: 1.0,
            last_transport_rect: None,
            scrub_preview: None,
            last_scrub_seek: Instant::now() - SCRUB_SEEK_INTERVAL,
            fullscreen: false,
            last_error: None,
            last_title_sent: String::new(),
        }
    }

    fn show_error(&mut self, message: impl Into<String>) {
        self.last_error = Some((message.into(), Instant::now()));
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
        if kind == BackendKind::LibVlc && self.controller.playlist.current_index().is_some() {
            let _ = self.controller.load_current();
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
        let pointer_moved = ctx.input(|i| {
            i.raw
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::PointerMoved(_)))
        });
        if pointer_moved {
            self.last_activity = Instant::now();
        }

        // Keyboard shortcuts (skip while a text field has focus).
        if !ctx.wants_keyboard_input() {
            self.handle_shortcuts(ctx);
        }

        // Controls visibility (hover-to-hide).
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

        let overlays_open =
            self.show_playlist || self.show_equalizer || self.show_help || self.show_open;
        let recent_error = self
            .last_error
            .as_ref()
            .map(|(_, at)| at.elapsed() < Duration::from_secs(6))
            .unwrap_or(false);
        let target = if !self.controller.state.is_playing()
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
                        self.fullscreen = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    } else {
                        self.show_help = false;
                        self.show_equalizer = false;
                        self.show_open = false;
                    }
                }
                egui::Key::F => {
                    self.fullscreen = !self.fullscreen;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                }
                egui::Key::ArrowLeft => {
                    let seconds = if ctrl {
                        60
                    } else if shift {
                        3
                    } else {
                        10
                    };
                    if let Err(e) = self.controller.seek_relative(-seconds) {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::ArrowRight => {
                    let seconds = if ctrl {
                        60
                    } else if shift {
                        3
                    } else {
                        10
                    };
                    if let Err(e) = self.controller.seek_relative(seconds) {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::ArrowUp => {
                    let vol = self.controller.state.volume + 0.05;
                    if let Err(e) = self.controller.set_volume(vol) {
                        self.show_error(e.to_string());
                    }
                }
                egui::Key::ArrowDown => {
                    let vol = self.controller.state.volume - 0.05;
                    if let Err(e) = self.controller.set_volume(vol) {
                        self.show_error(e.to_string());
                    }
                }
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
                egui::Key::L => self.controller.cycle_loop_mode(),
                egui::Key::R => self.controller.toggle_shuffle(),
                egui::Key::B => self.cycle_audio_track(),
                egui::Key::V => self.cycle_subtitle_track(),
                egui::Key::E => self.show_equalizer = !self.show_equalizer,
                egui::Key::O => self.show_open = !self.show_open,
                egui::Key::F1 => self.show_help = !self.show_help,
                _ => {}
            }
        }
    }

    fn enqueue_dropped(&mut self, dropped: &[egui::DroppedFile]) {
        let was_idle = self.controller.state.state == PlaybackState::Idle;
        let start_index = self.controller.playlist.len();
        let mut first_index: Option<usize> = None;
        for (n, file) in dropped.iter().enumerate() {
            if let Some(path) = &file.path {
                let _ = self.controller.enqueue(path.to_string_lossy().into_owned());
                if first_index.is_none() {
                    first_index = Some(start_index + n);
                }
            }
        }
        if first_index.is_none() {
            self.show_error("Dropped items had no usable file path");
            return;
        }
        if was_idle || !self.controller.state.is_playing() {
            if let Some(index) = first_index {
                if let Err(e) = self.controller.play_index(index) {
                    self.show_error(e.to_string());
                }
            }
        }
    }

    fn enqueue_source(&mut self, play_now: bool) {
        let source = self.open_path.trim().to_string();
        if source.is_empty() {
            self.show_error("Enter a file path or URL first");
            return;
        }
        let _ = self.controller.enqueue(source);
        if play_now {
            let index = self.controller.playlist.len() - 1;
            if let Err(e) = self.controller.play_index(index) {
                self.show_error(e.to_string());
            }
        }
        self.open_path.clear();
        // The open dialog itself is closed by the caller (it owns the local
        // `open` flag egui is holding).
    }

    fn cycle_audio_track(&mut self) {
        let tracks = self.controller.tracks().clone();
        if tracks.audio.is_empty() {
            self.show_error("No audio tracks available");
            return;
        }
        let current = tracks.selected_audio;
        let next = cycle_id(&tracks.audio.iter().map(|t| t.id).collect::<Vec<_>>(), current);
        if let Err(e) = self.controller.set_audio_track(next) {
            self.show_error(e.to_string());
        }
    }

    fn cycle_subtitle_track(&mut self) {
        let tracks = self.controller.tracks().clone();
        if tracks.subtitle.is_empty() {
            // Cycling with no tracks simply toggles subtitles off.
            let _ = self.controller.set_subtitle_track(None);
            return;
        }
        let ids: Vec<u32> = tracks.subtitle.iter().map(|t| t.id).collect();
        // VLC-style cycle includes the "disabled" pseudo-track.
        let current = tracks.selected_subtitle;
        let candidates: Vec<Option<u32>> = std::iter::once(None)
            .chain(ids.into_iter().map(Some))
            .collect();
        let position = current
            .and_then(|c| candidates.iter().position(|cand| *cand == Some(c)))
            .map(|p| (p + 1) % candidates.len())
            .unwrap_or(0);
        if let Err(e) = self.controller.set_subtitle_track(candidates[position]) {
            self.show_error(e.to_string());
        }
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn draw_panels(&mut self, ctx: &egui::Context) {
        self.draw_top_bar(ctx);
        if self.show_playlist {
            self.draw_playlist_drawer(ctx);
        }
    }

    fn draw_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.strong("VLC-Rust Modern");

                let (badge, color) = match self.backend_kind {
                    BackendKind::LibVlc => ("libvlc", ACCENT),
                    BackendKind::Stub => ("demo (stub)", egui::Color32::from_rgb(0x6b, 0xb0, 0xf0)),
                };
                let badge = egui::RichText::new(format!(" {badge} "))
                    .small()
                    .color(color);
                let hint = if self.backend_kind == BackendKind::Stub {
                    "Simulated playback — files do not decode.\nBuild with \
                     --features libvlc for real playback."
                } else {
                    "Real playback through libvlc (runtime loaded)."
                };
                ui.add(
                    egui::Button::new(badge)
                        .fill(egui::Color32::from_black_alpha(60))
                        .rounding(egui::Rounding::same(6.0)),
                )
                .on_hover_text(hint);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("≡").clicked() {
                        self.show_playlist = !self.show_playlist;
                    }
                    if ui.small_button("?").clicked() {
                        self.show_help = !self.show_help;
                    }
                    if ui.small_button("EQ").clicked() {
                        self.show_equalizer = !self.show_equalizer;
                    }
                    if ui.small_button("Open").clicked() {
                        self.show_open = !self.show_open;
                    }
                });
            });
            ui.add_space(2.0);
        });
    }

    fn draw_playlist_drawer(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("playlist_drawer")
            .resizable(true)
            .default_width(300.0)
            .min_width(220.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.strong("Playlist");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            self.controller.playlist.clear();
                        }
                        if ui.small_button("＋ Add").clicked() {
                            self.show_open = true;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    let len = self.controller.playlist.len();
                    if len == 0 {
                        ui.label("Playlist is empty.");
                        ui.label("Drag & drop files here, or press O to open a path/URL.");
                        return;
                    }
                    let current = self.controller.playlist.current_index();
                    let items: Vec<(usize, String, String)> = self
                        .controller
                        .playlist
                        .items()
                        .iter()
                        .enumerate()
                        .map(|(index, item)| (index, item.title.clone(), item.source.clone()))
                        .collect();
                    for (index, title, source) in items {
                        let is_current = current == Some(index);
                        let marker = if is_current { "▶ " } else { "" };
                        ui.horizontal(|ui| {
                            let width = ui.available_width() - 34.0;
                            let btn = egui::Button::new(
                                egui::RichText::new(format!("{marker}{title}")).size(13.0),
                            )
                            .fill(if is_current {
                                egui::Color32::from_rgba_premultiplied(230, 140, 7, 70)
                            } else {
                                egui::Color32::TRANSPARENT
                            })
                            .rounding(egui::Rounding::same(6.0));
                            if ui
                                .add_sized([width, 22.0], btn)
                                .on_hover_text(source)
                                .clicked()
                            {
                                if let Err(e) = self.controller.play_index(index) {
                                    self.show_error(e.to_string());
                                }
                            }
                            if ui.small_button("✕").on_hover_text("Remove").clicked() {
                                self.controller.playlist.remove(index);
                            }
                        });
                    }
                });

                ui.separator();
                ui.strong("Bookmarks");
                egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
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
                            if ui.small_button("✕").clicked() {
                                self.controller.remove_bookmark(bookmark.id);
                            }
                        });
                    }
                });
                if ui
                    .button("＋ Bookmark this position")
                    .on_hover_text("Save the current position")
                    .clicked()
                {
                    let _ = self.controller.add_bookmark("Bookmark");
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let loop_label = match self.controller.state.loop_mode {
                        LoopMode::Off => "🔁 Off",
                        LoopMode::All => "🔁 All",
                        LoopMode::One => "🔁 One",
                    };
                    if ui.button(loop_label).clicked() {
                        self.controller.cycle_loop_mode();
                    }
                    let shuffle = self.controller.state.shuffle;
                    if ui
                        .add(egui::Button::new("🔀").fill(if shuffle {
                            egui::Color32::from_rgba_premultiplied(230, 140, 7, 90)
                        } else {
                            egui::Color32::TRANSPARENT
                        }))
                        .clicked()
                    {
                        self.controller.toggle_shuffle();
                    }
                });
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
                                    .size(24.0)
                                    .weak(),
                            );
                            ui.add_space(10.0);
                            ui.label(
                                egui::RichText::new(
                                    "Drag & drop files, press O to open a path/URL, or N for next.",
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
                                let _ = self.controller.enqueue("Sintel Trailer (simulated).mp4");
                                let index = self.controller.playlist.len() - 1;
                                if let Err(e) = self.controller.play_index(index) {
                                    self.show_error(e.to_string());
                                }
                            }
                        });
                    });
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        // "Video surface" placeholder.
                        let size = egui::vec2(ui.available_width() - 60.0, 240.0);
                        let (rect, _) =
                            ui.allocate_exact_size(size, egui::Sense::hover());
                        ui.painter().rect_filled(
                            rect,
                            egui::Rounding::same(12.0),
                            egui::Color32::from_black_alpha(220),
                        );
                        ui.painter().text(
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
                        ui.painter().text(
                            egui::pos2(rect.center().x, rect.bottom() - 24.0),
                            egui::Align2::CENTER_CENTER,
                            sub,
                            egui::FontId::proportional(13.0),
                            egui::Color32::from_white_alpha(140),
                        );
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
            });
    }

    fn draw_transport(&mut self, ctx: &egui::Context) {
        if self.controls_alpha <= 0.0 {
            self.last_transport_rect = None;
            return;
        }
        let bg = egui::Color32::from_black_alpha(
            (BAR_BG_ALPHA as f32 * self.controls_alpha) as u8,
        );

        let area = egui::Area::new(egui::Id::new("transport_bar"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -12.0])
            .order(egui::Order::Foreground)
            .movable(false)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(bg)
                    .rounding(egui::Rounding::same(14.0))
                    .show(ui, |ui| {
                        ui.add_space(10.0);
                        // Row 1: scrub bar + time labels.
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            let duration = self.controller.state.duration;
                            let fraction = self
                                .scrub_preview
                                .unwrap_or_else(|| self.controller.state.progress());
                            let width = ui.available_width() - 160.0;
                            self.scrub_bar(ui, width, fraction);
                            ui.add_space(6.0);
                            let shown_pos = self
                                .scrub_preview
                                .map(|f| Duration::from_secs_f32(duration.as_secs_f32() * f))
                                .unwrap_or(self.controller.state.position);
                            let label = if duration.is_zero() {
                                fmt_time(shown_pos)
                            } else {
                                format!("{} / {}", fmt_time(shown_pos), fmt_time(duration))
                            };
                            ui.label(egui::RichText::new(label).small());
                            ui.add_space(14.0);
                        });
                        ui.add_space(4.0);
                        // Row 2: transport controls.
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);

                            if icon_button(ui, "⏮", "Previous").clicked() {
                                if let Err(e) = self.controller.play_prev() {
                                    self.show_error(e.to_string());
                                }
                            }
                            let play_icon = if self.controller.state.is_playing() {
                                "⏸"
                            } else {
                                "⏵"
                            };
                            if icon_button(ui, play_icon, "Play / pause (Space)")
                                .clicked()
                            {
                                if let Err(e) = self.controller.toggle_play() {
                                    self.show_error(e.to_string());
                                }
                            }
                            if icon_button(ui, "⏭", "Next").clicked() {
                                if let Err(e) = self.controller.play_next() {
                                    self.show_error(e.to_string());
                                }
                            }
                            if icon_button(ui, "⏹", "Stop (S)").clicked() {
                                if let Err(e) = self.controller.stop() {
                                    self.show_error(e.to_string());
                                }
                            }

                            ui.separator();

                            // Volume.
                            let mute_icon = if self.controller.state.muted {
                                "🔇"
                            } else {
                                "🔊"
                            };
                            if icon_button(ui, mute_icon, "Mute (M)").clicked() {
                                if let Err(e) = self.controller.toggle_mute() {
                                    self.show_error(e.to_string());
                                }
                            }
                            let mut vol = self.controller.state.volume;
                            let slider = egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false);
                            if ui
                                .add_sized([90.0, 20.0], slider)
                                .on_hover_text("Volume (↑/↓)")
                                .changed()
                            {
                                if let Err(e) = self.controller.set_volume(vol) {
                                    self.show_error(e.to_string());
                                }
                            }

                            ui.separator();

                            // Speed.
                            let speed_label =
                                format!("{:.2}× ▾", self.controller.state.rate);
                            ui.menu_button(speed_label, |ui| {
                                for rate in [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0] {
                                    if ui
                                        .selectable_label(
                                            (self.controller.state.rate - rate).abs()
                                                < f32::EPSILON,
                                            format!("{rate:.2}×"),
                                        )
                                        .clicked()
                                    {
                                        if let Err(e) = self.controller.set_rate(rate) {
                                            self.show_error(e.to_string());
                                        }
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Playback speed");

                            // A-B loop. Labels are formatted up front so
                            // the immutable borrow ends before the mutable
                            // controller calls below.
                            let (a_label, a_active, b_label, b_active) = {
                                let ab = &self.controller.state.ab_loop;
                                (
                                    ab.a.map(|a| format!("A {}", fmt_time(a)))
                                        .unwrap_or_else(|| "A —".to_string()),
                                    ab.a.is_some(),
                                    ab.b.map(|b| format!("B {}", fmt_time(b)))
                                        .unwrap_or_else(|| "B —".to_string()),
                                    ab.b.is_some(),
                                )
                            };
                            if ui
                                .add(ab_button(&a_label, a_active))
                                .on_hover_text("Set loop point A at the current position")
                                .clicked()
                            {
                                if let Err(e) = self.controller.mark_loop_a() {
                                    self.show_error(e.to_string());
                                }
                            }
                            if ui
                                .add(ab_button(&b_label, b_active))
                                .on_hover_text("Set loop point B at the current position")
                                .clicked()
                            {
                                if let Err(e) = self.controller.mark_loop_b() {
                                    self.show_error(e.to_string());
                                }
                            }
                            if ui
                                .small_button("✕")
                                .on_hover_text("Clear A-B loop")
                                .clicked()
                            {
                                if let Err(e) = self.controller.clear_loop() {
                                    self.show_error(e.to_string());
                                }
                            }

                            ui.separator();

                            // Track selectors.
                            self.draw_track_menus(ui);

                            if ui.small_button("EQ").on_hover_text("Equalizer (E)").clicked() {
                                self.show_equalizer = !self.show_equalizer;
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.add_space(10.0);
                                let loop_label = match self.controller.state.loop_mode {
                                    LoopMode::Off => "🔁",
                                    LoopMode::All => "🔁+",
                                    LoopMode::One => "🔁1",
                                };
                                if ui
                                    .small_button(loop_label)
                                    .on_hover_text("Loop: Off / All / One (L)")
                                    .clicked()
                                {
                                    self.controller.cycle_loop_mode();
                                }
                                let shuffle = self.controller.state.shuffle;
                                if ui
                                    .add(egui::Button::new("🔀").small().fill(if shuffle {
                                        egui::Color32::from_rgba_premultiplied(230, 140, 7, 90)
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    }))
                                    .on_hover_text("Shuffle (R)")
                                    .clicked()
                                {
                                    self.controller.toggle_shuffle();
                                }
                            });
                            ui.add_space(10.0);
                        });
                        ui.add_space(10.0);
                    });
            });

        self.last_transport_rect = Some(area.response.rect);
    }

    fn scrub_bar(&mut self, ui: &mut egui::Ui, width: f32, fraction: f32) {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::click_and_drag());
        let painter = ui.painter();

        painter.rect_filled(
            rect,
            egui::Rounding::same(7.0),
            egui::Color32::from_white_alpha(28),
        );
        let fill = egui::Rect::from_min_size(
            rect.left_bottom(),
            egui::vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
        );
        painter.rect_filled(
            fill,
            egui::Rounding::same(7.0),
            egui::Color32::from_rgba_premultiplied(230, 140, 7, 200),
        );

        if response.hovered() || response.dragged() {
            if let Some(pointer) = response.interact_pointer_pos() {
                painter.circle_filled(
                    egui::pos2(pointer.x, rect.center().y),
                    7.0,
                    egui::Color32::WHITE,
                );
            }
        }

        // Compute the pointer fraction for live preview and throttled seeking.
        let pointer_fraction = |response: &egui::Response| {
            response.interact_pointer_pos().map(|p| {
                ((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)
            })
        };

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
    }

    fn draw_track_menus(&mut self, ui: &mut egui::Ui) {
        let tracks = self.controller.tracks().clone();

        let audio_label = format!("Audio: {}", tracks.audio_label());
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

        let sub_label = format!("Subtitles: {}", tracks.subtitle_label());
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
                self.open_path = String::new();
                // Reuse the open dialog with subtitle intent.
                self.open_subtitle_mode = true;
                self.show_open = true;
            }
        });
    }

    fn draw_windows(&mut self, ctx: &egui::Context) {
        self.draw_open_window(ctx);
        self.draw_equalizer_window(ctx);
        self.draw_help_window(ctx);
        self.draw_error_toast(ctx);
    }

    fn draw_open_window(&mut self, ctx: &egui::Context) {
        // egui's Window holds the `&mut bool` from `.open()` across `.show()`,
        // so it must NOT borrow from `self` — the closure also captures
        // `&mut self`. Use a local flag and sync it back afterwards.
        let mut open = self.show_open;
        let subtitle_mode = self.open_subtitle_mode;
        let close = std::cell::Cell::new(false);
        egui::Window::new(if subtitle_mode {
            "Load external subtitle"
        } else {
            "Open media"
        })
        .open(&mut open)
        .default_width(460.0)
        .show(ctx, |ui| {
            if subtitle_mode {
                ui.label("Path of the .srt/.ass subtitle file to attach:");
            } else {
                ui.label("File path or URL (http, https, rtsp, mms…):");
            }
            let edit = egui::TextEdit::singleline(&mut self.open_path)
                .hint_text("/path/to/media.mp4 or https://example.com/stream.m3u8")
                .desired_width(430.0);
            let response = ui.add(edit);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if subtitle_mode {
                    let attach = ui.button("Attach to current media").clicked()
                        && !self.open_path.trim().is_empty();
                    if attach {
                        let path = self.open_path.trim().to_string();
                        if let Err(e) = self.controller.add_subtitle_file(&path) {
                            self.show_error(e.to_string());
                        }
                        self.open_path.clear();
                        self.open_subtitle_mode = false;
                        close.set(true);
                    }
                } else {
                    if ui.button("Play now").clicked() {
                        self.enqueue_source(true);
                        close.set(true);
                    }
                    if ui.button("Add to playlist").clicked() {
                        self.enqueue_source(false);
                        close.set(true);
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.open_path.clear();
                    self.open_subtitle_mode = false;
                    close.set(true);
                }
            });
            if subtitle_mode {
                response.request_focus();
            }
        });
        self.show_open = open && !close.get();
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
            .default_width(520.0)
            .show(ctx, |ui| {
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
                    ("O", "Open path/URL"),
                    ("F1", "This help"),
                ] {
                    ui.horizontal(|ui| {
                        ui.monospace(combo);
                        ui.label(action);
                    });
                }

                ui.add_space(10.0);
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

                if let Some(diag) = &self.libvlc_diagnostics {
                    ui.add_space(10.0);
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
            .map(|(_, at)| at.elapsed() >= Duration::from_secs(6))
            .unwrap_or(true);
        if expired {
            self.last_error = None;
            return;
        }
        if let Some((message, _)) = &self.last_error {
            let area = egui::Area::new(egui::Id::new("error_toast"))
                .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -110.0])
                .order(egui::Order::Foreground)
                .movable(false)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_premultiplied(90, 20, 20, 220))
                        .rounding(egui::Rounding::same(8.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(message)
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

        self.draw_panels(ctx);
        self.draw_central(ctx);
        self.draw_transport(ctx);
        self.draw_windows(ctx);

        // Drive smooth UI at ~60 FPS while playing or fading; let egui idle
        // (near-zero CPU) otherwise.
        let busy = self.controller.state.is_playing()
            || self.scrub_preview.is_some()
            || self.controls_alpha > 0.0 && self.controls_alpha < 0.98;
        if busy {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Small square icon button used across the transport bar.
fn icon_button(ui: &mut egui::Ui, icon: &str, tooltip: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(icon).size(16.0))
            .min_size(egui::vec2(34.0, 30.0))
            .rounding(egui::Rounding::same(8.0)),
    )
    .on_hover_text(tooltip)
}

fn ab_button(label: &str, active: bool) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).size(12.0))
        .fill(if active {
            egui::Color32::from_rgba_premultiplied(230, 140, 7, 90)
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

/// Create the best available backend: real libvlc when the feature is
/// compiled in and the runtime can be found; the stub demo backend otherwise.
/// Returns the backend, its kind, and (on libvlc failure) diagnostics for the
/// Help window.
fn create_best_backend(_hw_accel: bool) -> (BoxedBackend, BackendKind, Option<String>) {
    #[cfg(feature = "libvlc")]
    {
        match backend_libvlc::create_backend_with_hw_accel(_hw_accel) {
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
        (
            Box::new(backend_stub::StubBackend::new()) as BoxedBackend,
            BackendKind::Stub,
            None,
        )
    }
}
