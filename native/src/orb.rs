// The arc reactor — plain 2D painting, no assets, no shaders.
//
// A cyan core, nested glow rings, a tick ring and three counter-rotating arc
// segments. "Energy" (0..1) drives the pulse: it rises while the brain is
// thinking and settles when the answer lands.

use eframe::egui::{vec2, Align2, Color32, FontId, Painter, Pos2, Shape, Stroke};

const TAU: f32 = std::f32::consts::TAU;

pub struct OrbState {
    pub accent: Color32,
    pub energy: f32,
    pub label: &'static str,
}

pub fn draw(painter: &Painter, center: Pos2, radius: f32, time: f64, state: &OrbState) {
    let t = time as f32;
    let accent = state.accent;
    let energy = state.energy.clamp(0.0, 1.0);
    // Only real work (energies above idle) speeds the orb up, so standby is
    // clearly calmer than listening, processing or a tool call.
    let work = ((energy - 0.28) / 0.72).clamp(0.0, 1.0);
    let breathe = 0.5 + 0.5 * (t * 0.9).sin();
    let live = 0.55 + 0.45 * breathe + work * 0.6;

    // Housing
    painter.circle_stroke(center, radius, Stroke::new(1.0_f32, accent.gamma_multiply(0.14)));
    painter.circle_stroke(
        center,
        radius * 0.88,
        Stroke::new(1.0_f32, accent.gamma_multiply(0.08)),
    );

    // Standby turns slowly (spin 0.18, about one turn a minute); busy turns
    // faster, a bright dot orbits the arcs and a wave runs outward, so work is
    // easy to see from a distance.
    let spin = 0.18 + work * 3.3;

    // Tick ring
    for i in 0..72 {
        let angle = i as f32 / 72.0 * TAU - t * 0.08 * spin;
        let major = i % 6 == 0;
        let (inner, outer) = if major { (0.93, 0.995) } else { (0.955, 0.978) };
        painter.line_segment(
            [
                on_circle(center, radius * inner, angle),
                on_circle(center, radius * outer, angle),
            ],
            Stroke::new(
                if major { 1.4_f32 } else { 1.0_f32 },
                accent.gamma_multiply(if major { 0.42 } else { 0.18 }),
            ),
        );
    }

    // Counter-rotating arcs
    arc(painter, center, radius * 0.82, t * 0.55 * spin, 0.55, 0.30, accent.gamma_multiply(0.75));
    arc(painter, center, radius * 0.72, -t * 0.85 * spin, 0.34, 0.18, accent.gamma_multiply(0.55));
    arc(
        painter,
        center,
        radius * 0.63,
        t * 1.15 * spin,
        0.22,
        0.12,
        accent.gamma_multiply(live.min(1.0)),
    );

    // Orbiting dot on the outer arc, with a soft halo.
    let dot = on_circle(center, radius * 0.82, t * (0.16 + work * 3.2));
    painter.circle_filled(
        dot,
        radius * (0.045 + 0.05 * work),
        accent.gamma_multiply(0.10 + 0.16 * work),
    );
    painter.circle_filled(
        dot,
        radius * (0.016 + 0.014 * work),
        accent.gamma_multiply(0.45 + 0.55 * work),
    );

    // Outward wave while busy.
    if work > 0.1 {
        let wave = (t * 1.3).fract();
        painter.circle_stroke(
            center,
            radius * (0.25 + 0.72 * wave),
            Stroke::new(1.5_f32, accent.gamma_multiply(0.45 * work * (1.0 - wave))),
        );
    }

    // Inner glow
    for (i, scale) in [0.56_f32, 0.50, 0.44].into_iter().enumerate() {
        let alpha = (0.10 + 0.05 * i as f32) * live;
        painter.circle_stroke(
            center,
            radius * scale,
            Stroke::new(1.0_f32, accent.gamma_multiply(alpha)),
        );
    }

    // Radial spokes — the "ruler" feel from the concept, kept subtle.
    for i in 0..36 {
        let angle = i as f32 / 36.0 * TAU + t * 0.22 * spin;
        let len = if i % 3 == 0 { 0.05 } else { 0.028 };
        painter.line_segment(
            [
                on_circle(center, radius * 0.40, angle),
                on_circle(center, radius * (0.40 + len), angle),
            ],
            Stroke::new(1.0_f32, accent.gamma_multiply(0.12 + work * 0.25)),
        );
    }

    // Core
    let pulse = 0.30 + 0.012 * (t * 3.0).sin() + energy * 0.02;
    painter.circle_filled(center, radius * (pulse * 1.9), accent.gamma_multiply(0.05 * live));
    painter.circle_filled(center, radius * pulse, accent.gamma_multiply(0.20 + energy * 0.25));
    painter.circle_filled(
        center,
        radius * pulse * 0.55,
        Color32::from_rgb(226, 252, 255).gamma_multiply(0.75 + energy * 0.25),
    );

    if !state.label.is_empty() {
        painter.text(
            center + vec2(0.0, radius * 0.30),
            Align2::CENTER_CENTER,
            state.label,
            FontId::proportional(12.0),
            accent.gamma_multiply(0.85),
        );
    }
}

/// Three evenly spaced arcs of `span` radians, starting at `rotation`.
fn arc(painter: &Painter, center: Pos2, radius: f32, rotation: f32, span: f32, gap: f32, color: Color32) {
    const SEGMENTS: usize = 3;
    const STEPS: usize = 28;
    for s in 0..SEGMENTS {
        let start = rotation + s as f32 * (TAU / SEGMENTS as f32) + gap;
        let points: Vec<Pos2> = (0..=STEPS)
            .map(|i| on_circle(center, radius, start + (i as f32 / STEPS as f32) * span))
            .collect();
        painter.add(Shape::line(points, Stroke::new(2.0_f32, color)));
    }
}

fn on_circle(center: Pos2, radius: f32, angle: f32) -> Pos2 {
    center + vec2(angle.cos(), angle.sin()) * radius
}
