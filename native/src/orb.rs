// The arc reactor — plain 2D painting, no assets, no shaders.
//
// Same idea as the console's hero: a cyan core, nested glow rings, a tick ring
// and three counter-rotating arc segments. "Energy" (0..1) drives the pulse:
// it rises while the brain is thinking and falls back when the answer lands.

use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Shape, Stroke};

const TAU: f32 = std::f32::consts::TAU;

pub struct OrbState {
    pub accent: Color32,
    pub energy: f32,
    pub label: String,
}

pub fn draw(painter: &Painter, center: Pos2, radius: f32, time: f64, state: &OrbState) {
    let t = time as f32;
    let accent = state.accent;
    let energy = state.energy.clamp(0.0, 1.0);
    let breathe = 0.5 + 0.5 * (t * 1.6).sin();
    let live = 0.55 + 0.45 * breathe + energy * 0.6;

    // --- outer housing -----------------------------------------------------
    painter.circle_stroke(center, radius, Stroke::new(1.0_f32, accent.gamma_multiply(0.14)));
    painter.circle_stroke(
        center,
        radius * 0.88,
        Stroke::new(1.0_f32, accent.gamma_multiply(0.08)),
    );

    // --- tick ring ---------------------------------------------------------
    for i in 0..72 {
        let angle = i as f32 / 72.0 * TAU - t * 0.08;
        let major = i % 6 == 0;
        let inner = radius * if major { 0.93 } else { 0.955 };
        let outer = radius * if major { 0.995 } else { 0.978 };
        let alpha = if major { 0.42 } else { 0.18 };
        painter.line_segment(
            [on_circle(center, inner, angle), on_circle(center, outer, angle)],
            Stroke::new(
                if major { 1.4_f32 } else { 1.0_f32 },
                accent.gamma_multiply(alpha),
            ),
        );
    }

    // --- counter-rotating arcs --------------------------------------------
    arc(painter, center, radius * 0.82, t * 0.55, 0.55, 0.30, accent.gamma_multiply(0.75));
    arc(painter, center, radius * 0.72, -t * 0.85, 0.34, 0.18, accent.gamma_multiply(0.55));
    arc(painter, center, radius * 0.63, t * 1.15, 0.22, 0.12, accent.gamma_multiply(live.min(1.0)));

    // --- inner glow --------------------------------------------------------
    for (i, scale) in [0.56f32, 0.50, 0.44].iter().enumerate() {
        let alpha = (0.10 + 0.05 * i as f32) * live;
        painter.circle_stroke(
            center,
            radius * scale,
            Stroke::new(1.0_f32, accent.gamma_multiply(alpha)),
        );
    }

    // Radial spokes: the "ruler" feel from the concept, kept subtle.
    for i in 0..36 {
        let angle = i as f32 / 36.0 * TAU + t * 0.22;
        let len = if i % 3 == 0 { 0.05 } else { 0.028 };
        painter.line_segment(
            [
                on_circle(center, radius * 0.40, angle),
                on_circle(center, radius * (0.40 + len), angle),
            ],
            Stroke::new(1.0_f32, accent.gamma_multiply(0.12 + energy * 0.25)),
        );
    }

    // --- core --------------------------------------------------------------
    let pulse = 0.30 + 0.012 * (t * 3.0).sin() + energy * 0.02;
    painter.circle_filled(center, radius * (pulse * 1.9), accent.gamma_multiply(0.05 * live));
    painter.circle_filled(center, radius * pulse, accent.gamma_multiply(0.20 + energy * 0.25));
    painter.circle_filled(
        center,
        radius * pulse * 0.55,
        Color32::from_rgb(226, 252, 255).gamma_multiply(0.75 + energy * 0.25),
    );

    // --- centre label ------------------------------------------------------
    if !state.label.is_empty() {
        painter.text(
            center + eframe::egui::vec2(0.0, radius * 0.30),
            Align2::CENTER_CENTER,
            &state.label,
            FontId::proportional(12.0),
            accent.gamma_multiply(0.85),
        );
    }
}

fn arc(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    rotation: f32,
    span: f32,
    gap: f32,
    color: Color32,
) {
    let segments = 3;
    for s in 0..segments {
        let start = rotation + s as f32 * (TAU / segments as f32) + gap;
        let points: Vec<Pos2> = (0..=28)
            .map(|i| {
                let a = start + (i as f32 / 28.0) * span;
                on_circle(center, radius, a)
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new(2.0_f32, color)));
    }
}

fn on_circle(center: Pos2, radius: f32, angle: f32) -> Pos2 {
    center + eframe::egui::vec2(angle.cos(), angle.sin()) * radius
}
