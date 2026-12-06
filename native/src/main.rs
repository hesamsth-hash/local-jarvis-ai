// JARVIS — native desktop console.
//
// No webview, no HTML, no CSS, no JavaScript runtime: the window, the layout
// and every pixel of the arc reactor are drawn by this program. The browser
// build still exists in src/ while this one grows to cover it.
//
// Run it:  cargo run --release            (from this folder)
// Point it at your brain (defaults to Ollama):
//   JARVIS_LLM_URL=http://127.0.0.1:11434/v1/chat/completions
//   JARVIS_LLM_MODEL=llama3.2
//
// This file owns the app state and layout; orb.rs paints the reactor,
// sys.rs samples the machine, brain.rs talks to the local model.

mod brain;
mod orb;
mod sys;

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText, Sense, Stroke};

const BG: Color32 = Color32::from_rgb(8, 14, 24);
const PANEL: Color32 = Color32::from_rgb(11, 19, 32);
const LINE: Color32 = Color32::from_rgb(26, 45, 66);
const CYAN: Color32 = Color32::from_rgb(64, 226, 255);
const DIM: Color32 = Color32::from_rgb(118, 156, 178);
const TEXT: Color32 = Color32::from_rgb(206, 232, 244);
const AMBER: Color32 = Color32::from_rgb(255, 178, 92);

/// Transcript is capped so a long session can't grow without bound.
const MAX_TURNS: usize = 200;
const COMPOSER_HEIGHT: f32 = 210.0;

struct Turn {
    from_user: bool,
    text: String,
    error: bool,
}

struct Jarvis {
    input: String,
    turns: Vec<Turn>,
    stats: sys::Stats,
    stats_rx: Receiver<sys::Stats>,
    reply_rx: Receiver<Result<String, String>>,
    reply_tx: Sender<Result<String, String>>,
    brain: brain::LlmConfig,
    busy: bool,
    /// egui time at first frame, so the animation starts at zero.
    born: f64,
    /// Grab keyboard focus on the next frame (startup).
    want_focus: bool,
}

impl Jarvis {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_style(&cc.egui_ctx);

        let (stats_tx, stats_rx) = channel();
        sys::spawn(stats_tx);
        let (reply_tx, reply_rx) = channel();

        Self {
            input: String::new(),
            turns: vec![Turn {
                from_user: false,
                text: "Console is native now. Ask me something.".to_string(),
                error: false,
            }],
            stats: sys::Stats::default(),
            stats_rx,
            reply_rx,
            reply_tx,
            brain: brain::LlmConfig::from_env(),
            busy: false,
            born: cc.egui_ctx.input(|i| i.time),
            want_focus: true,
        }
    }

    fn push(&mut self, from_user: bool, text: String, error: bool) {
        self.turns.push(Turn {
            from_user,
            text,
            error,
        });
        if self.turns.len() > MAX_TURNS {
            self.turns.drain(..self.turns.len() - MAX_TURNS);
        }
    }

    /// Queue the typed line. The request runs on a worker thread and answers
    /// through `reply_rx`, so the window never blocks on the model.
    fn submit(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();

        // Local command: works even while the brain is busy.
        if text == "/clear" {
            self.turns.clear();
            return;
        }
        if self.busy {
            return;
        }

        self.push(true, text.clone(), false);
        self.busy = true;

        let (url, model) = (self.brain.url.clone(), self.brain.model.clone());
        let tx = self.reply_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let answer = brain::ask(&url, &model, &text);
            let _ = tx.send(answer);
            ctx.request_repaint(); // the answer arrived off-thread
        });
    }

    fn poll(&mut self) {
        while let Ok(stats) = self.stats_rx.try_recv() {
            self.stats = stats;
        }
        while let Ok(reply) = self.reply_rx.try_recv() {
            self.busy = false;
            match reply {
                Ok(text) => self.push(false, text, false),
                Err(error) => self.push(false, error, true),
            }
        }
    }

    fn status(&self) -> (&'static str, Color32) {
        if !self.stats.ready() {
            ("STARTING", DIM)
        } else if self.busy {
            ("THINKING", AMBER)
        } else {
            ("READY", CYAN)
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        let (state, color) = self.status();
        egui::TopBottomPanel::top("top")
            .exact_height(46.0)
            .frame(panel_frame(10.0))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("J A R V I S").size(14.0).color(CYAN).monospace());
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("LOCAL CONSOLE · NATIVE")
                            .size(9.0)
                            .color(DIM)
                            .monospace(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(egui::vec2(9.0, 9.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.0, color);
                        ui.label(RichText::new(state).size(9.0).color(color).monospace());
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(self.brain.display())
                                .size(10.0)
                                .color(DIM)
                                .monospace(),
                        );
                        ui.label(RichText::new("·").size(10.0).color(LINE));
                        ui.label(
                            RichText::new(&self.stats.host)
                                .size(10.0)
                                .color(DIM)
                                .monospace(),
                        );
                    });
                });
            });
    }

    fn readout(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("readout")
            .exact_width(250.0)
            .resizable(false)
            .frame(panel_frame(14.0))
            .show(ctx, |ui| {
                section_label(ui, "MACHINE");
                ui.add_space(4.0);

                let cpu = self.stats.cpu.clamp(0.0, 100.0);
                meter(ui, "CPU", &format!("{cpu:.0}%"), cpu / 100.0);

                let ram = if self.stats.ram_total > 0 {
                    self.stats.ram_used as f32 / self.stats.ram_total as f32
                } else {
                    0.0
                };
                meter(
                    ui,
                    "RAM",
                    &format!(
                        "{:.1} / {:.1} GB",
                        sys::gb(self.stats.ram_used),
                        sys::gb(self.stats.ram_total)
                    ),
                    ram,
                );

                row(ui, "CORES", &self.stats.cores.to_string());
                row(ui, "UPTIME", &sys::uptime_text(self.stats.uptime));

                ui.add_space(12.0);
                section_label(ui, "SYSTEM");
                ui.add_space(4.0);
                ui.label(RichText::new(&self.stats.os).size(10.5).color(TEXT));

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        RichText::new("ENTER sends · ESC quits · /clear wipes")
                            .size(9.0)
                            .color(DIM)
                            .monospace(),
                    );
                });
            });
    }

    /// Returns true when the user pressed ENTER with text to send.
    fn composer(&mut self, ctx: &egui::Context) -> bool {
        let mut submit = false;
        egui::TopBottomPanel::bottom("composer")
            .exact_height(COMPOSER_HEIGHT)
            .frame(panel_frame(14.0))
            .show(ctx, |ui| {
                let transcript_height = (ui.available_height() - 34.0).max(60.0);
                egui::ScrollArea::vertical()
                    .max_height(transcript_height)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for turn in &self.turns {
                            let (who, color) = match (turn.from_user, turn.error) {
                                (true, _) => ("YOU", DIM),
                                (false, true) => ("JARVIS · error", AMBER),
                                (false, false) => ("JARVIS", CYAN),
                            };
                            ui.label(RichText::new(who).size(9.0).color(color).monospace());
                            ui.label(RichText::new(&turn.text).size(13.0).color(TEXT));
                            ui.add_space(6.0);
                        }
                        if self.busy {
                            ui.label(RichText::new("…").size(13.0).color(DIM));
                        }
                    });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("▸").size(14.0).color(CYAN));
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .hint_text(if self.busy {
                                "waiting on the brain…"
                            } else {
                                "type, then ENTER"
                            })
                            .desired_width(f32::INFINITY)
                            .text_color(TEXT)
                            .font(egui::FontId::proportional(14.0)),
                    );

                    if self.want_focus {
                        field.request_focus();
                        self.want_focus = false;
                    }

                    // The one place ENTER means "send": the text field owns the
                    // key (focused now, or it just surrendered focus to it).
                    // Re-focus straight away so the next line can be typed
                    // without clicking the box again.
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if enter && (field.has_focus() || field.lost_focus()) {
                        field.request_focus();
                        submit = true;
                    }
                });
            });
        submit
    }
}

impl eframe::App for Jarvis {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        self.top_bar(ctx);
        self.readout(ctx);
        let submit = self.composer(ctx);
        if submit {
            self.submit(ctx);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG))
            .show(ctx, |ui| {
                let (canvas, painter) =
                    ui.allocate_painter(ui.available_size(), Sense::hover());
                let rect = canvas.rect;
                let radius = (rect.width().min(rect.height()) * 0.34).max(90.0);
                let time = ctx.input(|i| i.time) - self.born;

                orb::draw(
                    &painter,
                    rect.center(),
                    radius,
                    time,
                    &orb::OrbState {
                        accent: if self.busy { AMBER } else { CYAN },
                        energy: if self.busy {
                            0.55 + 0.45 * (time * 3.0).sin() as f32
                        } else {
                            0.15 + 0.10 * (time * 0.9).sin() as f32
                        },
                        label: if self.busy {
                            "PROCESSING"
                        } else if self.stats.ready() {
                            "STANDBY"
                        } else {
                            "BOOTING"
                        },
                    },
                );
            });

        // Animate; egui repaints on input anyway.
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

fn install_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(6.0, 6.0);
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = BG;
    style.visuals.extreme_bg_color = Color32::from_rgb(6, 11, 19);
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    style.visuals.selection.bg_fill = Color32::from_rgb(16, 64, 84);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, CYAN);
    ctx.set_style(style);
}

fn panel_frame(margin: f32) -> egui::Frame {
    egui::Frame::none()
        .fill(PANEL)
        .inner_margin(egui::Margin::same(margin))
        .stroke(Stroke::new(1.0_f32, LINE))
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(9.0).color(DIM).monospace().strong());
}

/// Label and value on one line, no bar.
fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(9.5).color(DIM).monospace());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value).size(9.5).color(TEXT).monospace());
        });
    });
}

/// Label and value, then a thin cyan bar for the proportion.
fn meter(ui: &mut egui::Ui, label: &str, value: &str, fraction: f32) {
    row(ui, label, value);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 5.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 2.5, Color32::from_rgb(17, 29, 43));
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.0 {
        let mut filled = rect;
        filled.set_width((rect.width() * fraction).max(2.0));
        painter.rect_filled(filled, 2.5, CYAN.gamma_multiply(0.9));
    }
    ui.add_space(4.0);
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("JARVIS — Local Console")
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([900.0, 620.0]),
        ..Default::default()
    };

    eframe::run_native(
        "JARVIS",
        options,
        Box::new(|cc| Ok(Box::new(Jarvis::new(cc)))),
    )
}
