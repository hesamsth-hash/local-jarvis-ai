// JARVIS — native desktop console.
//
// No webview, no HTML, no CSS, no JavaScript runtime: the window, the layout
// and every pixel of the arc reactor are drawn by this program. The browser
// build still exists in src/ while this one grows to cover it.
//
// Run it:  cargo run --release            (from this folder)
// Point it at your brain:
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

use eframe::egui::{self, Color32, RichText, Stroke};

const BG: Color32 = Color32::from_rgb(8, 14, 24);
const PANEL: Color32 = Color32::from_rgb(11, 19, 32);
const LINE: Color32 = Color32::from_rgb(26, 45, 66);
const CYAN: Color32 = Color32::from_rgb(64, 226, 255);
const DIM: Color32 = Color32::from_rgb(118, 156, 178);
const TEXT: Color32 = Color32::from_rgb(206, 232, 244);
const AMBER: Color32 = Color32::from_rgb(255, 178, 92);

struct Turn {
    mine: bool,
    text: String,
    failed: bool,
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
    started: f64,
    focus_input: bool,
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
                mine: false,
                text: "Console is native now. Ask me something.".to_string(),
                failed: false,
            }],
            stats: sys::Stats::default(),
            stats_rx,
            reply_rx,
            reply_tx,
            brain: brain::LlmConfig::from_env(),
            busy: false,
            started: cc.egui_ctx.input(|i| i.time),
            focus_input: true,
        }
    }

    fn send(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();
        if text.is_empty() || self.busy {
            return;
        }
        self.input.clear();

        if text == "/clear" {
            self.turns.clear();
            return;
        }

        self.turns.push(Turn {
            mine: true,
            text: text.clone(),
            failed: false,
        });
        self.busy = true;

        let url = self.brain.url.clone();
        let model = self.brain.model.clone();
        let tx = self.reply_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let answer = brain::ask(&url, &model, &text);
            let _ = tx.send(answer);
            // Wake the UI thread: the answer arrived on a worker.
            ctx.request_repaint();
        });
    }

    fn pump(&mut self) {
        let mut got = false;
        while let Ok(stats) = self.stats_rx.try_recv() {
            self.stats = stats;
            got = true;
        }
        while let Ok(reply) = self.reply_rx.try_recv() {
            self.busy = false;
            match reply {
                Ok(text) => self.turns.push(Turn {
                    mine: false,
                    text,
                    failed: false,
                }),
                Err(error) => self.turns.push(Turn {
                    mine: false,
                    text: error,
                    failed: true,
                }),
            }
            got = true;
        }
        let _ = got;
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top")
            .exact_height(46.0)
            .frame(panel_frame(10.0))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new("J A R V I S")
                            .size(14.0)
                            .color(CYAN)
                            .monospace(),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("LOCAL CONSOLE · NATIVE")
                            .size(9.0)
                            .color(DIM)
                            .monospace(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.status_pill(ui);
                        ui.add_space(12.0);
                        let host = if self.stats.host.is_empty() {
                            "…".to_string()
                        } else {
                            self.stats.host.clone()
                        };
                        ui.label(RichText::new(host).size(10.0).color(DIM).monospace());
                        ui.label(RichText::new("·").size(10.0).color(LINE));
                        ui.label(RichText::new(self.brain.display()).size(10.0).color(DIM).monospace());
                    });
                });
            });
    }

    fn status_pill(&mut self, ui: &mut egui::Ui) {
        let (color, label) = if !self.stats.online {
            (DIM, "STARTING")
        } else if self.busy {
            (AMBER, "THINKING")
        } else {
            (CYAN, "READY")
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(58.0, 16.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::monospace(9.0),
            color,
        );
        painter.circle_filled(
            egui::pos2(rect.left() + 52.0, rect.center().y),
            3.0,
            color,
        );
    }

    fn readout(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("readout")
            .exact_width(260.0)
            .resizable(false)
            .frame(panel_frame(14.0))
            .show(ctx, |ui| {
                ui.add_space(2.0);
                section_label(ui, "MACHINE");
                ui.add_space(6.0);

                let cpu = self.stats.cpu.clamp(0.0, 100.0);
                meter(ui, "CPU", &format!("{:.0}%", cpu), cpu / 100.0, CYAN);

                let ram_frac = if self.stats.ram_total > 0 {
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
                    ram_frac,
                    CYAN,
                );

                let fibre = (self.stats.cores as f32 / 32.0).clamp(0.05, 1.0);
                meter(ui, "CORES", &format!("{}", self.stats.cores), fibre, DIM);
                meter(
                    ui,
                    "UPTIME",
                    &sys::uptime_text(self.stats.uptime),
                    (self.stats.uptime as f32 / 86_400.0).clamp(0.02, 1.0),
                    DIM,
                );

                ui.add_space(14.0);
                section_label(ui, "SYSTEM");
                ui.add_space(4.0);
                let os = if self.stats.os.is_empty() {
                    "—".to_string()
                } else {
                    self.stats.os.clone()
                };
                ui.label(RichText::new(os).size(10.5).color(TEXT));
                ui.label(
                    RichText::new(format!("native window · {} fps", 60))
                        .size(9.5)
                        .color(DIM),
                );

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

    fn composer(&mut self, ctx: &egui::Context) -> bool {
        let mut submit = false;
        egui::TopBottomPanel::bottom("composer")
            .exact_height(210.0)
            .frame(panel_frame(14.0))
            .show(ctx, |ui| {
                let height = ui.available_height() - 44.0;
                egui::ScrollArea::vertical()
                    .max_height(height.max(60.0))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for turn in &self.turns {
                            ui.add_space(2.0);
                            let (who, color) = if turn.mine {
                                ("YOU", DIM)
                            } else if turn.failed {
                                ("JARVIS · error", AMBER)
                            } else {
                                ("JARVIS", CYAN)
                            };
                            ui.label(RichText::new(who).size(9.0).color(color).monospace());
                            ui.label(RichText::new(&turn.text).size(13.0).color(TEXT));
                            ui.add_space(4.0);
                        }
                        if self.busy {
                            ui.label(RichText::new("…").size(13.0).color(DIM));
                        }
                    });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("▸").size(14.0).color(CYAN));
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .hint_text(if self.busy {
                                "waiting on the brain…"
                            } else {
                                "type, or press ENTER"
                            })
                            .desired_width(f32::INFINITY)
                            .text_color(TEXT)
                            .font(egui::FontId::proportional(14.0)),
                    );
                    if self.focus_input {
                        response.request_focus();
                        self.focus_input = false;
                    }
                    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }
                });
            });
        submit
    }
}

impl eframe::App for Jarvis {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump();

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !self.busy {
            // The text field may not hold focus (e.g. after clicking the orb).
            if self.input.trim().is_empty() {
                self.focus_input = true;
            } else {
                self.send(ctx);
            }
        }

        self.top_bar(ctx);
        self.readout(ctx);
        let submit = self.composer(ctx);
        if submit {
            self.send(ctx);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG))
            .show(ctx, |ui| {
                let (response, painter) =
                    ui.allocate_painter(ui.available_size(), egui::Sense::hover());
                let rect = response.rect;
                let radius = (rect.width().min(rect.height()) * 0.34).max(90.0);
                let time = ctx.input(|i| i.time) - self.started;

                let accent = if self.busy { AMBER } else { CYAN };
                let energy = if self.busy {
                    0.55 + 0.45 * (time * 3.0).sin() as f32
                } else {
                    0.15 + 0.10 * (time * 0.9).sin() as f32
                };
                let label = if self.busy {
                    "PROCESSING"
                } else if self.stats.online {
                    "STANDBY"
                } else {
                    "BOOTING"
                };
                orb::draw(
                    &painter,
                    rect.center(),
                    radius,
                    time,
                    &orb::OrbState {
                        accent,
                        energy,
                        label: label.to_string(),
                    },
                );

                painter.text(
                    egui::pos2(rect.center().x, rect.center().y + radius * 1.35),
                    egui::Align2::CENTER_CENTER,
                    "J.A.R.V.I.S",
                    egui::FontId::monospace(11.0),
                    DIM,
                );
            });

        // 60 fps while animating; egui repaints on input anyway.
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
    ui.label(
        RichText::new(text)
            .size(9.0)
            .color(DIM)
            .monospace()
            .strong(),
    );
}

fn meter(ui: &mut egui::Ui, label: &str, value: &str, fraction: f32, accent: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(9.5).color(DIM).monospace());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value).size(9.5).color(TEXT).monospace());
        });
    });
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 5.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 2.5, Color32::from_rgb(17, 29, 43));
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.0 {
        let mut filled = rect;
        filled.set_width((rect.width() * fraction).max(2.0));
        painter.rect_filled(filled, 2.5, accent.gamma_multiply(0.9));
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
