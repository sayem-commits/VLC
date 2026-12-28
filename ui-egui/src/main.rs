//! VLC-Rust Modern — desktop entry point (eframe/egui, GPU rendered).
//!
//! Run with:
//!
//! ```sh
//! cargo run -p ui-egui                 # demo/stub backend, no VLC needed
//! cargo run -p ui-egui --features libvlc   # real playback via libvlc
//! ```

mod app;
mod icons;
mod settings;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VLC-Rust Modern")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([960.0, 540.0]),
        ..Default::default()
    };

    eframe::run_native(
        "VLC-Rust Modern",
        options,
        Box::new(|cc| Box::new(app::VlcApp::new(cc)) as Box<dyn eframe::App>),
    )
}
