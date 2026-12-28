//! Crisp vector icons drawn with egui primitives.
//!
//! The transport bar and app rail draw their glyphs from here instead of
//! relying on emoji/emoji fonts, so the UI looks identical on every machine
//! and stays sharp at any DPI. Every icon renders inside the rect it is
//! given, scaled to the smaller edge.

use eframe::egui::{self, Color32, Pos2, Rect, Rounding, Shape, Stroke};

/// The icon set used across the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    Prev,
    Next,
    VolumeHigh,
    VolumeMute,
    Loop,
    Shuffle,
    Fullscreen,
    Menu,
    Plus,
    Close,
    Folder,
    Sliders,
    Pin,
    Globe,
    Info,
}

impl Icon {
    /// Draw the icon centered in `rect`, scaled to its smaller edge.
    pub fn draw(&self, painter: &egui::Painter, rect: Rect, color: Color32) {
        let s = rect.width().min(rect.height());
        let w = Stroke::new(s * 0.085, color);
        let pt = |nx: f32, ny: f32| {
            Pos2::new(rect.left() + rect.width() * nx, rect.top() + rect.height() * ny)
        };
        let c = rect.center();

        match self {
            Icon::Play => {
                painter.add(Shape::convex_polygon(
                    vec![pt(0.30, 0.22), pt(0.30, 0.78), pt(0.82, 0.50)],
                    color,
                    Stroke::NONE,
                ));
            }
            Icon::Pause => {
                let r = Rounding::same(s * 0.05);
                painter.rect_filled(Rect::from_min_max(pt(0.26, 0.22), pt(0.42, 0.78)), r, color);
                painter.rect_filled(Rect::from_min_max(pt(0.58, 0.22), pt(0.74, 0.78)), r, color);
            }
            Icon::Stop => {
                painter.rect_filled(
                    Rect::from_min_max(pt(0.26, 0.26), pt(0.74, 0.74)),
                    Rounding::same(s * 0.09),
                    color,
                );
            }
            Icon::Prev => {
                painter.rect_filled(
                    Rect::from_min_max(pt(0.18, 0.26), pt(0.26, 0.74)),
                    Rounding::ZERO,
                    color,
                );
                painter.add(Shape::convex_polygon(
                    vec![pt(0.80, 0.26), pt(0.80, 0.74), pt(0.32, 0.50)],
                    color,
                    Stroke::NONE,
                ));
            }
            Icon::Next => {
                painter.rect_filled(
                    Rect::from_min_max(pt(0.74, 0.26), pt(0.82, 0.74)),
                    Rounding::ZERO,
                    color,
                );
                painter.add(Shape::convex_polygon(
                    vec![pt(0.20, 0.26), pt(0.20, 0.74), pt(0.68, 0.50)],
                    color,
                    Stroke::NONE,
                ));
            }
            Icon::VolumeHigh | Icon::VolumeMute => {
                painter.add(Shape::convex_polygon(
                    vec![
                        pt(0.12, 0.40),
                        pt(0.26, 0.40),
                        pt(0.42, 0.24),
                        pt(0.42, 0.76),
                        pt(0.26, 0.60),
                        pt(0.12, 0.60),
                    ],
                    color,
                    Stroke::NONE,
                ));
                if *self == Icon::VolumeHigh {
                    let center = pt(0.42, 0.50);
                    painter.add(Shape::line(
                        arc_points(center, s * 0.16, -55.0, 55.0, 10),
                        w,
                    ));
                    painter.add(Shape::line(
                        arc_points(center, s * 0.27, -55.0, 55.0, 12),
                        w,
                    ));
                } else {
                    painter.add(Shape::line(
                        vec![pt(0.56, 0.38), pt(0.82, 0.62)],
                        w,
                    ));
                    painter.add(Shape::line(
                        vec![pt(0.56, 0.62), pt(0.82, 0.38)],
                        w,
                    ));
                }
            }
            Icon::Loop => {
                let radius = s * 0.30;
                let (start, end) = (240.0_f32, -60.0_f32);
                painter.add(Shape::line(
                    arc_points(c, radius, start, end, 22),
                    w,
                ));
                // Arrow head at the arc end, pointing along the tangent.
                let end_rad = end.to_radians();
                let tangent = Pos2::new(
                    c.x + radius * (-end_rad.sin()),
                    c.y + radius * (end_rad.cos()),
                );
                let tip = Pos2::new(
                    tangent.x + (tangent.x - c.x) * 0.0 + (-end_rad.sin()) * s * 0.14,
                    tangent.y + (end_rad.cos()) * s * 0.14,
                );
                let base1 = Pos2::new(
                    tangent.x + (-end_rad.cos()) * s * 0.09,
                    tangent.y + (end_rad.sin()) * s * 0.09,
                );
                let base2 = Pos2::new(
                    tangent.x - (-end_rad.cos()) * s * 0.09,
                    tangent.y - (end_rad.sin()) * s * 0.09,
                );
                painter.add(Shape::convex_polygon(
                    vec![tip, base1, base2],
                    color,
                    Stroke::NONE,
                ));
            }
            Icon::Shuffle => {
                painter.add(Shape::line(vec![pt(0.16, 0.28), pt(0.84, 0.72)], w));
                painter.add(Shape::line(vec![pt(0.16, 0.72), pt(0.84, 0.28)], w));
                painter.add(Shape::convex_polygon(
                    vec![pt(0.94, 0.72), pt(0.74, 0.62), pt(0.74, 0.82)],
                    color,
                    Stroke::NONE,
                ));
                painter.add(Shape::convex_polygon(
                    vec![pt(0.94, 0.28), pt(0.74, 0.18), pt(0.74, 0.38)],
                    color,
                    Stroke::NONE,
                ));
            }
            Icon::Fullscreen => {
                let (i, a) = (0.16_f32, 0.24_f32);
                let corners = [
                    (pt(i, i), pt(i + a, i), pt(i, i + a)),
                    (pt(1.0 - i, i), pt(1.0 - i - a, i), pt(1.0 - i, i + a)),
                    (
                        pt(i, 1.0 - i),
                        pt(i + a, 1.0 - i),
                        pt(i, 1.0 - i - a),
                    ),
                    (
                        pt(1.0 - i, 1.0 - i),
                        pt(1.0 - i - a, 1.0 - i),
                        pt(1.0 - i, 1.0 - i - a),
                    ),
                ];
                for (corner, along_x, along_y) in corners {
                    painter.add(Shape::line_segment([corner, along_x], w));
                    painter.add(Shape::line_segment([corner, along_y], w));
                }
            }
            Icon::Menu => {
                for ny in [0.30, 0.50, 0.70] {
                    painter.add(Shape::line_segment(
                        [pt(0.14, ny), pt(0.86, ny)],
                        w,
                    ));
                }
            }
            Icon::Plus => {
                painter.add(Shape::line_segment([pt(0.50, 0.20), pt(0.50, 0.80)], w));
                painter.add(Shape::line_segment([pt(0.20, 0.50), pt(0.80, 0.50)], w));
            }
            Icon::Close => {
                painter.add(Shape::line_segment([pt(0.24, 0.24), pt(0.76, 0.76)], w));
                painter.add(Shape::line_segment([pt(0.24, 0.76), pt(0.76, 0.24)], w));
            }
            Icon::Folder => {
                painter.add(Shape::convex_polygon(
                    vec![
                        pt(0.10, 0.30),
                        pt(0.36, 0.30),
                        pt(0.44, 0.40),
                        pt(0.90, 0.40),
                        pt(0.90, 0.74),
                        pt(0.10, 0.74),
                    ],
                    color,
                    Stroke::NONE,
                ));
            }
            Icon::Sliders => {
                for (ny, knob_x) in [(0.30, 0.62), (0.50, 0.30), (0.70, 0.76)] {
                    painter.add(Shape::line_segment(
                        [pt(0.12, ny), pt(0.88, ny)],
                        w,
                    ));
                    painter.circle_filled(pt(knob_x, ny), s * 0.085, color);
                }
            }
            Icon::Pin => {
                painter.circle_filled(pt(0.50, 0.34), s * 0.15, color);
                painter.add(Shape::line_segment(
                    [pt(0.32, 0.34), pt(0.68, 0.34)],
                    w,
                ));
                painter.add(Shape::line_segment(
                    [pt(0.50, 0.48), pt(0.50, 0.82)],
                    w,
                ));
            }
            Icon::Globe => {
                painter.circle_stroke(c, s * 0.32, w);
                painter.add(Shape::line_segment(
                    [pt(0.16, 0.50), pt(0.84, 0.50)],
                    w,
                ));
                // Meridian ellipse.
                let rx = s * 0.13;
                let ry = s * 0.32;
                let points: Vec<Pos2> = (0..=24)
                    .map(|i| {
                        let t = (i as f32 / 24.0) * std::f32::consts::TAU;
                        Pos2::new(c.x + rx * t.cos(), c.y + ry * t.sin())
                    })
                    .collect();
                painter.add(Shape::line(points, w));
            }
            Icon::Info => {
                painter.circle_stroke(c, s * 0.34, w);
                painter.circle_filled(pt(0.50, 0.32), s * 0.05, color);
                painter.add(Shape::line_segment(
                    [pt(0.50, 0.44), pt(0.50, 0.66)],
                    w,
                ));
            }
        }
    }
}

/// Points along a circular arc, `start_deg`..`end_deg` (screen coordinates,
/// y grows downward).
fn arc_points(center: Pos2, radius: f32, start_deg: f32, end_deg: f32, steps: usize) -> Vec<Pos2> {
    (0..=steps)
        .map(|i| {
            let deg = start_deg + (end_deg - start_deg) * (i as f32 / steps as f32);
            let rad = deg.to_radians();
            Pos2::new(center.x + radius * rad.cos(), center.y + radius * rad.sin())
        })
        .collect()
}
