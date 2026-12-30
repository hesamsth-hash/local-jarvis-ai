// JARVIS — native desktop console.
//
// No webview, no HTML, no CSS, no JavaScript runtime: the window, the layout
// and every pixel of the arc reactor are drawn by this program. The browser
// build still exists in src/ while this one grows to cover it.
//
// Run it:  cargo run --release            (from this folder)
// Talk:    hold Ctrl+Space, speak, let go
// Wake:    /wake on — say the wake phrase, then the command (JARVIS_WAKE
//          changes the phrase; it is "jarvis")
// Brain:   JARVIS_LLM_URL / JARVIS_LLM_MODEL / JARVIS_LLM_KEY (defaults to Ollama)
//          or /brain <name> for a local or cloud brain (/brain alone lists them)
// Hearing: JARVIS_WHISPER_MODEL (defaults to %USERPROFILE%\.jarvis\models\
//          ggml-base.en.bin), language JARVIS_WHISPER_LANG
// Speaking: Piper when installed (JARVIS_PIPER / JARVIS_PIPER_DIR /
//          JARVIS_PIPER_VOICE / JARVIS_PIPER_LENGTH_SCALE), otherwise the
//          Windows voice. JARVIS_PIPER_DIR is a ;-separated list of extra
//          folders that may hold piper.exe and voice models.
// Setup:  powershell -ExecutionPolicy Bypass -File native\setup-voice.ps1
// Check:  JARVIS.exe --voice-check prints the SPEAK row and its paths, then exits
//         JARVIS.exe --voice-list lists every voice the panel can pick
//         JARVIS.exe --voice-test speaks two lines and times each, then exits
//
// main.rs owns the state and layout; orb.rs paints the reactor, sys.rs samples
// the machine, brain.rs talks to the model, audio.rs captures the mic, stt.rs
// turns speech into text, tts.rs speaks the answers, shell.rs runs commands and
// opens things, input.rs simulates keyboard and mouse, and store.rs keeps the
// settings and the transcript between runs (in %USERPROFILE%\.jarvis).

mod audio;
mod brain;
mod files;
mod hotkey;
mod web;
mod input;
mod memory;
mod orb;
mod reminders;
mod rtl;
mod screen;
mod selftest;
mod setup;
mod stt;
mod store;
mod sys;
mod tools;
mod shell;
mod tray;
mod tts;
mod update;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Stroke};

use store::Turn;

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

/// One turn as the model sees it: long replies are cut, so one screen check or
/// log dump cannot fill the whole context window.
const TURN_CHARS: usize = 2000;
/// Total characters of older turns kept. The newest turns win.
const HISTORY_CHARS: usize = 6000;
/// How many dropped questions the note to the model recalls.
const RECALL_LINES: usize = 5;
/// How many earlier turns are looked at when building the history.
const HISTORY_TURNS: usize = 40;

/// How much sound the wake word keeps ready, so the phrase is not cut off.
const WAKE_ROLL: f32 = 1.0;
/// Microphone level that counts as someone speaking.
const WAKE_LEVEL: f32 = 0.12;
/// How long the command after the wake phrase may take.
const WAKE_WINDOW: Duration = Duration::from_secs(4);

/// What a line handed to the speech model is for.
#[derive(Clone, Copy, PartialEq)]
enum SttJob {
    /// Push-to-talk: always a command.
    Talk,
    /// Wake mode: only a line with the wake phrase is a command.
    Wake,
}

/// Chat messages for the model, oldest first, kept under `HISTORY_CHARS`.
///
/// The transcript itself is never cut: only what the model is shown is. Turns
/// that no longer fit become one short note naming the questions that fell out,
/// so the brain still knows what the session is about.
fn history_messages(turns: &[&Turn]) -> Vec<serde_json::Value> {
    let mut kept: Vec<serde_json::Value> = Vec::new();
    let mut used = 0;
    let mut dropped: Vec<String> = Vec::new();

    // Newest first, so the budget goes to what was said last.
    for turn in turns.iter().rev() {
        if turn.error {
            continue;
        }
        let text = trim_chars(&turn.text, TURN_CHARS);
        let cost = text.chars().count();
        if used + cost > HISTORY_CHARS {
            if turn.from_user {
                dropped.push(trim_chars(&turn.text, 80));
            }
            continue;
        }
        used += cost;
        let role = if turn.from_user { "user" } else { "assistant" };
        kept.push(serde_json::json!({ "role": role, "content": text }));
    }
    kept.reverse();

    if !dropped.is_empty() {
        dropped.truncate(RECALL_LINES);
        dropped.reverse();
        let note = format!(
            "Earlier in this conversation the user asked: {}",
            dropped.join(" · ")
        );
        kept.insert(0, serde_json::json!({ "role": "user", "content": note }));
    }
    kept
}

/// Split a heard line at the wake phrase. The result is what follows the
/// phrase — empty when the line was only the phrase — or None when the phrase
/// is missing. The phrase must be a whole word, so "jarvis" does not match
/// "jarvisos". The result is lower case: it is a command, not prose.
fn wake_command(heard: &str, phrase: &str) -> Option<String> {
    let heard = heard.to_lowercase();
    let phrase = phrase.trim().to_lowercase();
    if phrase.is_empty() {
        return None;
    }
    let mut from = 0;
    while let Some(at) = heard[from..].find(&phrase) {
        let start = from + at;
        let end = start + phrase.len();
        let before_ok = heard[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !c.is_alphanumeric());
        let after_ok = heard[end..]
            .chars()
            .next()
            .map_or(true, |c| !c.is_alphanumeric());
        if before_ok && after_ok {
            // Skip the punctuation and spaces between the phrase and the order.
            let rest = heard[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
            return Some(rest.trim().to_string());
        }
        from = end;
    }
    None
}

/// Cut a string to `limit` characters, marking the cut.
fn trim_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// Mix two colours; 0 gives `a`, 1 gives `b`.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0_f32, 1.0_f32);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        f(a.r(), b.r()),
        f(a.g(), b.g()),
        f(a.b(), b.b()),
        f(a.a(), b.a()),
    )
}

/// A small button that brightens under the mouse and sinks a little while it is
/// pressed, so a click has a visible answer.
fn anim_button(
    ui: &mut egui::Ui,
    text: &str,
    fill: Color32,
    glow: Color32,
    text_color: Color32,
    hot: Color32,
) -> egui::Response {
    let font = egui::FontId::monospace(10.0);
    let width = ui.fonts(|f| {
        f.layout_no_wrap(text.to_string(), font.clone(), text_color)
            .size()
            .x
    }) + 18.0_f32;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 22.0_f32), Sense::click());
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12_f32);
    let press = ui.ctx().animate_bool_with_time(
        response.id.with("press"),
        response.is_pointer_button_down_on(),
        0.05_f32,
    );
    let sunk = rect.translate(egui::vec2(0.0, press * 1.5_f32));
    let painter = ui.painter();
    let edge = mix(fill, glow, hover);
    painter.rect_filled(sunk, 5.0_f32, edge);
    painter.rect_stroke(sunk, 5.0_f32, Stroke::new(1.0_f32, mix(LINE, glow, hover.max(0.45_f32))));
    painter.text(
        sunk.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        mix(text_color, hot, hover),
    );
    response
}

/// The first line of a tool result, cut short, for the step line in the panel.
fn step_result(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    trim_chars(line, 72)
}

struct Jarvis {
    input: String,
    turns: Vec<Turn>,
    stats: sys::Stats,
    stats_rx: Receiver<sys::Stats>,
    reply_rx: Receiver<Result<String, String>>,
    reply_tx: Sender<Result<String, String>>,
    /// Results of /run, which are shown but never spoken.
    local_rx: Receiver<Result<String, String>>,
    local_tx: Sender<Result<String, String>>,
    /// Live text streamed from the model before the final reply arrives.
    stream_rx: Receiver<String>,
    stream_tx: Sender<String>,
    live: String,
    /// Tool steps of the current answer: the tool line, and None while it runs
    /// or Some(short result) when it is done. Shown in the transcript like an
    /// agent tool chain.
    steps: Vec<(String, Option<String>)>,
    step_rx: Receiver<String>,
    step_tx: Sender<String>,
    /// True while an answer runs, so the STOP button can cancel it.
    asking: bool,
    /// Number of the current answer run. STOP raises it; a worker with an old
    /// number sees the change and sends nothing more.
    run: Arc<AtomicU64>,
    /// The brain is in the middle of a tool call; the orb spins faster.
    tool_busy: bool,
    /// Words of the reply the voice has not said yet, so the first sentence can
    /// start before the last one has been written.
    speech_left: String,
    /// True once this reply made a sound; the whole text is then not said again.
    spoke: bool,
    /// How many sentences of this reply the voice has said already.
    spoken_lines: usize,
    /// Read out a whole long answer instead of its first few sentences.
    speech_full: bool,
    /// True while the FACTS window is open.
    facts_open: bool,
    /// Fact being edited in the FACTS window: its index and the text so far.
    fact_edit: Option<(usize, String)>,
    /// Text typed into the add-fact field of the FACTS window.
    fact_new: String,
    /// True while the HELP window is open.
    help_open: bool,
    /// OS input simulation (mouse, keyboard), ported from the Tauri commands.
    input_state: std::sync::Arc<input::InputState>,
    brain: brain::LlmConfig,
    /// Persisted between runs: speech on/off, and the brain address if set here.
    settings: store::Settings,
    /// The three brain fields as typed in the side panel, before saving.
    brain_url_input: String,
    brain_model_input: String,
    brain_key_input: String,
    /// Test brain: a worker sends the result back for the panel.
    brain_test_rx: Receiver<Result<String, String>>,
    brain_test_tx: Sender<Result<String, String>>,
    brain_testing: bool,
    brain_test: Option<Result<String, String>>,
    /// Voice and mic setup run from the panel: state and its result.
    setup_rx: Receiver<Result<String, String>>,
    setup_tx: Sender<Result<String, String>>,
    setup_running: bool,
    setup_result: Option<Result<String, String>>,
    /// True while the VOICE check panel is open.
    voice_check_open: bool,
    /// Local brains found on this machine: scan channel, last result, and
    /// whether the start-up scan already picked one by itself.
    local_scan_rx: Receiver<Vec<&'static str>>,
    local_scan_tx: Sender<Vec<&'static str>>,
    local_found: Option<Vec<&'static str>>,
    auto_picked: bool,
    /// Self-test: worker channel, last report, and whether it is running.
    self_test_rx: Receiver<String>,
    self_test_tx: Sender<String>,
    self_test: Option<String>,
    self_testing: bool,
    /// Self-update: results from the worker threads, and what the panel shows.
    update_rx: Receiver<Result<Option<String>, String>>,
    update_tx: Sender<Result<Option<String>, String>>,
    update_dl_rx: Receiver<Result<std::path::PathBuf, String>>,
    update_dl_tx: Sender<Result<std::path::PathBuf, String>>,
    update_checking: bool,
    update_available: Option<String>,
    update_checked: bool,
    update_downloading: bool,
    update_error: Option<String>,
    update_ready: Option<std::path::PathBuf>,
    /// The reactor logo, drawn in the top bar.
    logo: egui::TextureHandle,
    /// The window rect seen last frame, and when it last changed.
    window_rect: Option<store::WindowRect>,
    window_dirty_since: Option<Instant>,
    mic: Option<audio::Mic>,
    mic_error: Option<String>,
    mic_reported: bool,
    stt: stt::Transcriber,
    /// What each line with the speech model is for, oldest first.
    stt_jobs: VecDeque<SttJob>,
    speaker: tts::Speaker,
    /// Every installed Piper voice, for the picker in the side panel.
    voices: Vec<tts::Voice>,
    speech_on: bool,
    listening: bool,
    transcribing: bool,
    busy: bool,
    /// Wake word mode: the console watches the microphone while idle.
    wake_on: bool,
    wake_phrase: String,
    /// When the current wake capture started, if one is running.
    wake_from: Option<Instant>,
    /// True while the short rolling buffer is open.
    wake_rolling: bool,
    /// A wake line is with the speech model right now.
    wake_busy: bool,
    /// egui time at first frame, so the animation starts at zero.
    born: f64,
    /// Grab keyboard focus on the next frame (startup).
    want_focus: bool,
    /// True while this window has the keyboard, so a return to it can take the
    /// caret back instead of leaving the first keystroke nowhere.
    focus_seen: bool,
}

impl Jarvis {
    fn new(cc: &eframe::CreationContext<'_>, settings: store::Settings) -> Self {
        install_fonts(&cc.egui_ctx);
        install_style(&cc.egui_ctx);
        tray::spawn();

        let (stats_tx, stats_rx) = channel();
        sys::spawn(stats_tx);
        reminders::spawn();
        let (reply_tx, reply_rx) = channel();
        let (local_tx, local_rx) = channel();
        let (stream_tx, stream_rx) = channel();
        let (step_tx, step_rx) = channel();
        let (brain_test_tx, brain_test_rx) = channel();
        let (setup_tx, setup_rx) = channel();
        let (local_scan_tx, local_scan_rx) = channel();
        let (self_test_tx, self_test_rx) = channel();
        let (update_tx, update_rx) = channel();
        let (update_dl_tx, update_dl_rx) = channel();

        // A missing or busy microphone is not fatal: typing still works, and
        // the reason is shown rather than swallowed.
        let (mic, mic_error) = match audio::Mic::open() {
            Ok(mic) => (Some(mic), None),
            Err(error) => (None, Some(error)),
        };

        // What the console remembered: its own settings, and the conversation.
        let speech_on = settings.speech_on;
        if let Some(speed) = settings.speed {
            tts::set_speed(speed);
        }
        if let Some(voice) = &settings.voice {
            tts::set_voice(Some(std::path::PathBuf::from(voice)));
        }
        let voices = tts::voices();
        let settings_speech_full = settings.speech_full;
        let brain = loaded_brain(&settings);

        // The side-panel fields start on what the brain is using now.
        let brain_url_input = brain.url.clone();
        let brain_model_input = brain.model.clone();
        let brain_key_input = brain.key.clone().unwrap_or_default();

        let mut turns = store::load_history();
        if turns.is_empty() {
            turns.push(Turn {
                from_user: false,
                text: "Console is native now. Type, or hold Ctrl+Space and speak.".to_string(),
                error: false,
            });
        }

        // Look for local brains and run the self-test in the background, so
        // the window opens at once and the results arrive in the panel.
        {
            let tx = local_scan_tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let found = brain::detect_local();
                let _ = tx.send(found);
                ctx.request_repaint();
            });
        }
        {
            let url = brain.url.clone();
            let model = brain.model.clone();
            let key = brain.key.clone();
            let mic = match (&mic, &mic_error) {
                (Some(_), _) => Ok(()),
                (None, Some(error)) => Err(error.clone()),
                (None, None) => Err("No microphone was found on this PC.".to_string()),
            };
            let tx = self_test_tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let report = selftest::run(
                    selftest::BrainCheck {
                        url: &url,
                        model: &model,
                        key: key.as_deref(),
                    },
                    mic,
                );
                let _ = tx.send(report);
                ctx.request_repaint();
            });
        }

        // Look for a newer build on main in the background. A dev build skips it.
        update::clean_old();
        {
            let tx = update_tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let result = update::check();
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        let logo = cc.egui_ctx.load_texture(
            "jarvis-logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [64, 64],
                include_bytes!("../icons/jarvis-64.rgba"),
            ),
            egui::TextureOptions::LINEAR,
        );

        Self {
            input: String::new(),
            turns,
            stats: sys::Stats::default(),
            stats_rx,
            reply_rx,
            reply_tx,
            local_rx,
            local_tx,
            stream_rx,
            stream_tx,
            live: String::new(),
            steps: Vec::new(),
            step_rx,
            step_tx,
            asking: false,
            run: Arc::new(AtomicU64::new(0)),
            tool_busy: false,
            speech_left: String::new(),
            spoke: false,
            spoken_lines: 0,
            speech_full: settings_speech_full,
            facts_open: false,
            fact_edit: None,
            fact_new: String::new(),
            help_open: false,
            input_state: std::sync::Arc::new(input::InputState::new()),
            brain,
            brain_url_input,
            brain_model_input,
            brain_key_input,
            brain_test_rx,
            brain_test_tx,
            brain_testing: false,
            brain_test: None,
            setup_rx,
            setup_tx,
            setup_running: false,
            setup_result: None,
            voice_check_open: false,
            local_scan_rx,
            local_scan_tx,
            local_found: None,
            auto_picked: false,
            self_test_rx,
            self_test_tx,
            self_test: None,
            self_testing: false,
            update_rx,
            update_tx,
            update_dl_rx,
            update_dl_tx,
            update_checking: false,
            update_available: None,
            update_checked: false,
            update_downloading: false,
            update_error: None,
            update_ready: None,
            logo,
            window_rect: None,
            window_dirty_since: None,
            settings,
            mic,
            mic_error,
            mic_reported: false,
            stt: stt::Transcriber::new(),
            stt_jobs: VecDeque::new(),
            speaker: tts::Speaker::new(),
            voices,
            speech_on,
            listening: false,
            transcribing: false,
            busy: false,
            wake_on: false,
            wake_phrase: std::env::var("JARVIS_WAKE")
                .ok()
                .map(|phrase| phrase.trim().to_lowercase())
                .filter(|phrase| !phrase.is_empty())
                .unwrap_or_else(|| "jarvis".to_string()),
            wake_from: None,
            wake_rolling: false,
            wake_busy: false,
            born: cc.egui_ctx.input(|i| i.time),
            want_focus: true,
            focus_seen: true,
        }
    }

    fn push(&mut self, from_user: bool, text: String, error: bool) {
        self.turns.push(Turn {
            from_user,
            text: self.scrub(text),
            error,
        });
        if self.turns.len() > MAX_TURNS {
            self.turns.drain(..self.turns.len() - MAX_TURNS);
        }
        store::save_history(&self.turns);
    }

    /// Take any saved brain key out of a line, so it can never reach the
    /// transcript or the history file, even when a provider echoes it back.
    fn scrub(&self, text: String) -> String {
        let mut out = text;
        let mut secrets: Vec<&String> = self.settings.llm_keys.values().collect();
        if let Some(key) = &self.brain.key {
            secrets.push(key);
        }
        for secret in secrets {
            if secret.len() >= 8 && out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), "•••");
            }
        }
        out
    }

    /// Send a line to the brain. Runs on a worker thread; the answer arrives
    /// through `reply_rx` and is spoken if speech is on. The brain may call
    /// desktop tools (mouse, keyboard, screenshot, shell, ...) before answering;
    /// each call is executed here on the worker thread and its result is fed
    /// back to the model.
    fn ask(&mut self, ctx: &egui::Context, text: String) {
        self.push(true, text.clone(), false);
        self.busy = true;
        self.asking = true;
        self.live.clear();
        self.steps.clear();
        self.tool_busy = false;
        self.spoken_lines = 0;

        // Recent conversation history gives the brain multi-turn memory, trimmed
        // to a size budget so a long session or a huge reply cannot overflow it.
        // Skip the turn we just pushed (current user line) — it is added below.
        let prior: Vec<&Turn> = self
            .turns
            .iter()
            .rev()
            .skip(1)
            .take(HISTORY_TURNS)
            .rev()
            .collect();
        let history_msgs = history_messages(&prior);

        let (url, model) = (self.brain.url.clone(), self.brain.model.clone());
        let key = self.brain.key.clone();
        let tx = self.reply_tx.clone();
        let stream_tx = self.stream_tx.clone();
        let step_tx = self.step_tx.clone();
        let run = self.run.clone();
        let id = run.fetch_add(1, Ordering::SeqCst) + 1;
        let ctx = ctx.clone();
        let input = self.input_state.clone();
        std::thread::spawn(move || {
            let tools = tools::definitions();
            let stream_ctx = ctx.clone();
            let stream_run = run.clone();
            let mut sink = move |delta: &str| {
                // A stopped answer goes quiet at once, even if the model keeps
                // sending text.
                if stream_run.load(Ordering::SeqCst) != id {
                    return;
                }
                let _ = stream_tx.send(delta.to_string());
                stream_ctx.request_repaint();
            };
            let mut messages = vec![serde_json::json!({ "role": "system", "content": brain::SYSTEM })];
            messages.extend(history_msgs);
            messages.push(serde_json::json!({ "role": "user", "content": text }));

            let mut final_answer: Result<String, String> = Err("The brain didn't answer.".to_string());
            let mut last_result: Option<String> = None;
            for _ in 0..8 {
                if run.load(Ordering::SeqCst) != id {
                    return;
                }
                // A dropped connection or a busy provider gets two more tries,
                // so a short network blip does not lose the answer. Any text
                // streamed by the failed try is cleared first.
                let mut attempt = 0u32;
                let turn = loop {
                    if run.load(Ordering::SeqCst) != id {
                        return;
                    }
                    match brain::chat_turn_stream(&url, &model, key.as_deref(), &messages, &tools, &mut sink) {
                        Err(e) if attempt < 2 && brain::is_transient(&e) => {
                            attempt += 1;
                            let _ = step_tx.send("C".to_string());
                            let label = format!("retry {attempt} of 2");
                            let _ = step_tx.send(format!("S\t{label}"));
                            ctx.request_repaint();
                            std::thread::sleep(std::time::Duration::from_millis(1200 * attempt as u64));
                            let _ = step_tx.send(format!("D\t{label}\tthe brain was unreachable"));
                            ctx.request_repaint();
                        }
                        other => break other,
                    }
                };
                match turn {
                    Ok(brain::TurnResult::Final(t)) => {
                        final_answer = Ok(t);
                        break;
                    }
                    Ok(brain::TurnResult::ToolCalls(calls)) => {
                        // Record the assistant's tool request.
                        let assistant_calls: Vec<serde_json::Value> = calls
                            .iter()
                            .map(|c| {
                                serde_json::json!({
                                    "id": c.id,
                                    "type": "function",
                                    "function": {
                                        "name": c.name,
                                        "arguments": c.arguments.to_string(),
                                    }
                                })
                            })
                            .collect();
                        messages.push(serde_json::json!({
                            "role": "assistant",
                            "content": null,
                            "tool_calls": assistant_calls,
                        }));
                        let mut pending_image: Option<String> = None;
                        for call in &calls {
                            if run.load(Ordering::SeqCst) != id {
                                return;
                            }
                            // Tell the panel what the brain is doing, like an
                            // agent tool chain: one line per call, then the
                            // short result on the same line.
                            let label = tools::step_label(&call.name, &call.arguments);
                            let _ = step_tx.send(format!("S\t{label}"));
                            ctx.request_repaint();
                            // `look` attaches the screen to the conversation so the
                            // next turn can actually see it; normal tools return text.
                            let result = if call.name == "look" {
                                match screen::grab() {
                                    Ok((png, _, _)) => {
                                        pending_image = Some(format!(
                                            "data:image/png;base64,{}",
                                            tts::base64(&png)
                                        ));
                                        "Screenshot attached.".to_string()
                                    }
                                    Err(e) => e,
                                }
                            } else {
                                tools::execute(&call.name, &call.arguments, &input)
                            };
                            let _ = step_tx.send(format!("D\t{label}\t{}", step_result(&result)));
                            ctx.request_repaint();
                            last_result = Some(result.clone());
                            messages.push(serde_json::json!({
                                "role": "tool",
                                "tool_call_id": call.id,
                                "content": result,
                            }));
                        }
                        if let Some(image) = pending_image {
                            messages.push(serde_json::json!({
                                "role": "user",
                                "content": [
                                    { "type": "text", "text": "Here is the current screen." },
                                    { "type": "image_url", "image_url": { "url": image } },
                                ],
                            }));
                        }
                    }
                    Err(e) => {
                        final_answer = Err(e);
                        break;
                    }
                }
            }
            // A tool ran but the model wrote no closing sentence: show the last
            // tool result instead of an empty reply, so the user sees what was done.
            let empty = match &final_answer {
                Ok(text) => text.trim().is_empty(),
                Err(_) => true,
            };
            if empty {
                if let Some(result) = last_result {
                    final_answer = Ok(result);
                }
            }
            if run.load(Ordering::SeqCst) == id {
                let _ = tx.send(final_answer);
            }
            ctx.request_repaint();
        });
    }

    /// STOP: cancel the running answer and its tool chain. The worker keeps its
    /// old run number, so a late reply or tool step is dropped.
    fn stop(&mut self) {
        if !self.asking {
            return;
        }
        self.run.fetch_add(1, Ordering::SeqCst);
        self.asking = false;
        self.busy = false;
        self.tool_busy = false;
        self.live.clear();
        self.speech_left.clear();
        self.spoke = false;
        self.spoken_lines = 0;
        for step in &mut self.steps {
            if step.1.is_none() {
                step.1 = Some("stopped".to_string());
            }
        }
        self.push(false, "Stopped.".to_string(), false);
    }

    fn submit(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();

        if text == "/wake" || text.starts_with("/wake ") {
            let on = match text[5..].trim().to_lowercase().as_str() {
                "" => !self.wake_on,
                "on" => true,
                "off" => false,
                _ => {
                    self.push(false, "Usage: /wake on, /wake off".to_string(), true);
                    return;
                }
            };
            self.wake_on = on;
            // Forget any capture in flight; the next idle frame starts clean.
            self.wake_from = None;
            self.wake_rolling = false;
            self.wake_busy = false;
            if !on {
                // Close the microphone: an idle session should not record.
                if let Some(mic) = &self.mic {
                    mic.finish();
                }
            }
            self.push(
                false,
                format!(
                    "Wake word is {}. Phrase: \"{}\" — say it, then your order in one breath.",
                    if on { "on" } else { "off" },
                    self.wake_phrase
                ),
                false,
            );
            return;
        }
        if text == "/clear" {
            self.turns.clear();
            store::save_history(&self.turns);
            return;
        }
        if let Some(script) = text.strip_prefix("/run ") {
            if script.trim().is_empty() {
                self.push(false, "Nothing to run — try /run dir".to_string(), true);
                return;
            }
            self.busy = true;
            let tx = self.local_tx.clone();
            let ctx = ctx.clone();
            let script = script.to_string();
            std::thread::spawn(move || {
                let output = shell::run(&script, std::time::Duration::from_secs(30));
                let _ = tx.send(Ok(output.summary()));
                ctx.request_repaint();
            });
            return;
        }
        if let Some(target) = text.strip_prefix("/open ") {
            match shell::open(target.trim()) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if let Some(name) = text.strip_prefix("/app ") {
            match shell::launch_app(name.trim()) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/start ") {
            let mut parts = rest.split_whitespace();
            let program = parts.next().unwrap_or("").to_string();
            let args: Vec<String> = parts.map(str::to_string).collect();
            match shell::launch(&program, &args) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/notify ") {
            let (title, body) = match rest.split_once('|') {
                Some((a, b)) => (a.trim(), b.trim()),
                None => (rest.trim(), ""),
            };
            match shell::notify(title, body) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        // --- files, memory, reminders (ported from the web app) ---
        if text == "/ls" || text.starts_with("/ls ") {
            let dir = text.strip_prefix("/ls").unwrap_or("").trim();
            match files::list(dir) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if let Some(path) = text.strip_prefix("/read ") {
            match files::read(path.trim()) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/write ") {
            match rest.split_once('|') {
                Some((path, body)) => match files::write(path.trim(), body) {
                    Ok(message) => self.push(false, message, false),
                    Err(error) => self.push(false, error, true),
                },
                None => self.push(false, "Usage: /write <path>|<text>".to_string(), true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/cp ") {
            match rest.split_once('|') {
                Some((from, to)) => match files::copy(from.trim(), to.trim()) {
                    Ok(message) => self.push(false, message, false),
                    Err(error) => self.push(false, error, true),
                },
                None => self.push(false, "Usage: /cp <from>|<to>".to_string(), true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/cut ") {
            match rest.split_once('|') {
                Some((from, to)) => match files::rename(from.trim(), to.trim()) {
                    Ok(message) => self.push(false, message, false),
                    Err(error) => self.push(false, error, true),
                },
                None => self.push(false, "Usage: /cut <from>|<to>".to_string(), true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/mv ") {
            match rest.split_once('|') {
                Some((from, to)) => match files::rename(from.trim(), to.trim()) {
                    Ok(message) => self.push(false, message, false),
                    Err(error) => self.push(false, error, true),
                },
                None => self.push(false, "Usage: /mv <from>|<to>".to_string(), true),
            }
            return;
        }
        if let Some(path) = text.strip_prefix("/rm ") {
            match files::delete(path.trim()) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if let Some(fact) = text.strip_prefix("/remember ") {
            let message = memory::remember(fact);
            self.push(false, message, false);
            return;
        }
        if text == "/memory" || text.starts_with("/memory ") {
            let query = text.strip_prefix("/memory").unwrap_or("").trim().to_string();
            let message = memory::recall(&query);
            self.push(false, message, false);
            return;
        }
        if let Some(rest) = text.strip_prefix("/forget ") {
            let message = memory::forget(rest);
            self.push(false, message, false);
            return;
        }
        if let Some(rest) = text.strip_prefix("/remind ") {
            let rest = rest.trim();
            let (minutes, body) = match rest.split_once(char::is_whitespace) {
                Some((first, body)) => match first.parse::<i64>() {
                    Ok(minutes) => (minutes, body),
                    Err(_) => (0, rest),
                },
                None => (0, rest),
            };
            let message = reminders::add(body, minutes);
            self.push(false, message, false);
            return;
        }
        if text == "/search" || text.starts_with("/search ") {
            let query = text.strip_prefix("/search").unwrap_or("").trim().to_string();
            if query.is_empty() {
                self.push(false, "Usage: /search <words>".to_string(), true);
                return;
            }
            self.push(true, format!("/search {query}"), false);
            self.busy = true;
            let tx = self.local_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(web::search(&query));
                ctx.request_repaint();
            });
            return;
        }
        if text == "/weather" || text.starts_with("/weather ") {
            let place = text.strip_prefix("/weather").unwrap_or("").trim().to_string();
            if place.is_empty() {
                self.push(false, "Usage: /weather <city>".to_string(), true);
                return;
            }
            self.push(true, format!("/weather {place}"), false);
            self.busy = true;
            let tx = self.local_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(web::weather(&place));
                ctx.request_repaint();
            });
            return;
        }
        if text == "/reminders" {
            let message = reminders::list();
            self.push(false, message, false);
            return;
        }
        if text == "/export" {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let mut body = String::new();
            for turn in &self.turns {
                let who = if turn.from_user { "YOU" } else { "JARVIS" };
                body.push_str(&format!("**{who}:** {}\n\n", turn.text));
            }
            match files::write(&format!("transcript-{stamp}.md"), &body) {
                Ok(message) => self.push(false, message, false),
                Err(error) => self.push(false, error, true),
            }
            return;
        }
        if text == "/brain" || text.starts_with("/brain ") {
            let rest = text.trim_start_matches("/brain").trim();
            if rest.is_empty() {
                let names: Vec<&str> = brain::PROVIDERS.iter().map(|p| p.name).collect();
                self.push(
                    false,
                    format!(
                        "On {}, {}.\nChoices: {}.\nUse /brain <name> [model] — for example /brain groq, or /brain gemini gemini-3.5-flash-lite.",
                        self.brain.display(),
                        if self.brain.key.is_some() {
                            "with a key"
                        } else {
                            "with no key"
                        },
                        names.join(" · ")
                    ),
                    false,
                );
            } else {
                let mut parts = rest.split_whitespace();
                let name = parts.next().unwrap_or_default();
                let model = parts.next().map(str::to_string);
                match brain::provider(name) {
                    Some(provider) => {
                        self.switch_brain(provider, model);
                        let key = if self.brain.key.is_some() {
                            "A key is set, so it is used.".to_string()
                        } else if provider.key_env.is_empty() {
                            "No key is needed.".to_string()
                        } else {
                            format!(
                                "No key yet: open the brain panel and paste one, or start the app with {}=… (the panel saves it).",
                                provider.key_env
                            )
                        };
                        self.push(
                            false,
                            format!(
                                "Now on {} — {}. {} ({})\n{}",
                                provider.name,
                                self.brain.display(),
                                provider.note,
                                provider.model,
                                key
                            ),
                            false,
                        );
                    }
                    None => {
                        let names: Vec<&str> = brain::PROVIDERS.iter().map(|p| p.name).collect();
                        self.push(
                            false,
                            format!("Unknown brain \"{name}\". Try {}.", names.join(", ")),
                            true,
                        );
                    }
                }
            }
            return;
        }
        if text == "/speed" || text.starts_with("/speed ") {
            let rest = text.trim_start_matches("/speed").trim();
            if rest.is_empty() {
                self.push(
                    false,
                    format!(
                        "Speech speed is {:.2}. 1.00 is normal, less is faster (0.50 is the floor).\nTry /speed 0.75 for quick, /speed 1.15 for slow.",
                        tts::speed()
                    ),
                    false,
                );
            } else if let Ok(value) = rest.parse::<f32>() {
                let set = tts::set_speed(value);
                self.settings.speed = Some(set);
                self.settings.save();
                self.push(false, format!("Speech speed is now {set:.2}."), false);
            } else {
                self.push(false, "Give a number, for example /speed 0.8".to_string(), true);
            }
            return;
        }
        if text == "/status" {
            if self.stats.ready() {
                let message = sys::summary(&self.stats);
                self.push(false, message, false);
            } else {
                // The first readout needs a few seconds; wait on a thread so the
                // window keeps drawing, and print real numbers when they arrive.
                let tx = self.local_tx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Ok(sys::wait_summary(Duration::from_secs(15))));
                });
            }
            return;
        }
        // --- input simulation (ported from the Tauri commands) ---
        if let Some(rest) = text.strip_prefix("/move ") {
            let mut parts: Vec<&str> = rest.split_whitespace().collect();
            let relative = if parts.first() == Some(&"rel") {
                parts.remove(0);
                true
            } else {
                false
            };
            if parts.len() == 2 {
                if let (Ok(x), Ok(y)) = (parts[0].parse::<i32>(), parts[1].parse::<i32>()) {
                    match self.input_state.move_mouse(x, y, relative) {
                        Ok(m) => self.push(false, m, false),
                        Err(e) => self.push(false, e, true),
                    }
                    return;
                }
            }
            self.push(false, "Usage: /move [rel] <x> <y>".to_string(), true);
            return;
        }
        if let Some(rest) = text.strip_prefix("/click") {
            let mut parts = rest.split_whitespace();
            let button = parts.next().unwrap_or("left");
            let kind = parts.next().unwrap_or("click");
            match self.input_state.click(button, kind) {
                Ok(m) => self.push(false, m, false),
                Err(e) => self.push(false, e, true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/scroll ") {
            if let Ok(amount) = rest.trim().parse::<i32>() {
                match self.input_state.scroll(amount) {
                    Ok(m) => self.push(false, m, false),
                    Err(e) => self.push(false, e, true),
                }
                return;
            }
            self.push(false, "Usage: /scroll <amount>".to_string(), true);
            return;
        }
        if let Some(rest) = text.strip_prefix("/key ") {
            match self.input_state.key(rest.trim()) {
                Ok(m) => self.push(false, m, false),
                Err(e) => self.push(false, e, true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/type ") {
            match self.input_state.type_text(rest) {
                Ok(m) => self.push(false, m, false),
                Err(e) => self.push(false, e, true),
            }
            return;
        }
        if text == "/dblclick" {
            match self.input_state.double_click() {
                Ok(m) => self.push(false, m, false),
                Err(e) => self.push(false, e, true),
            }
            return;
        }
        if text == "/screenshot" {
            match screen::capture() {
                Ok(shot) => self.push(
                    false,
                    format!(
                        "Screenshot saved: {} ({}x{}).",
                        shot.path.display(),
                        shot.width,
                        shot.height
                    ),
                    false,
                ),
                Err(e) => self.push(false, e, true),
            }
            return;
        }
        if text == "/look" || text.starts_with("/look ") {
            let question = text.strip_prefix("/look").unwrap_or("").trim().to_string();
            let question = if question.is_empty() {
                "Describe what is on screen.".to_string()
            } else {
                question
            };
            self.push(true, format!("/look {question}"), false);
            self.busy = true;
            let (url, model) = (self.brain.url.clone(), self.brain.model.clone());
            let key = self.brain.key.clone();
            let tx = self.reply_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let result = (|| {
                    let (png, _, _) = screen::grab()?;
                    let uri = format!("data:image/png;base64,{}", tts::base64(&png));
                    brain::ask_image(&url, &model, key.as_deref(), &question, &uri)
                })();
                let _ = tx.send(result);
                ctx.request_repaint();
            });
            return;
        }
        if text == "/metrics" {
            match self.input_state.main_display() {
                Ok((w, h)) => self.push(false, format!("Main display: {w}x{h}.",), false),
                Err(e) => self.push(false, e, true),
            }
            return;
        }
        if let Some(rest) = text.strip_prefix("/drag ") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() >= 4 {
                if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
                    parts[0].parse::<i32>(),
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let steps = parts.get(4).and_then(|s| s.parse::<i32>().ok());
                    match self.input_state.drag(x1, y1, x2, y2, steps) {
                        Ok(m) => self.push(false, m, false),
                        Err(e) => self.push(false, e, true),
                    }
                    return;
                }
            }
            self.push(false, "Usage: /drag <x1> <y1> <x2> <y2> [steps]".to_string(), true);
            return;
        }
        if let Some(rest) = text.strip_prefix("/draw ") {
            let mut points = Vec::new();
            let mut ok = true;
            for token in rest.split_whitespace() {
                let (x, y) = match token.split_once(',') {
                    Some((a, b)) => match (a.parse::<i32>(), b.parse::<i32>()) {
                        (Ok(x), Ok(y)) => (x, y),
                        _ => {
                            ok = false;
                            break;
                        }
                    },
                    None => {
                        ok = false;
                        break;
                    }
                };
                points.push((x, y));
            }
            if ok && points.len() >= 2 {
                match self.input_state.draw(points) {
                    Ok(m) => self.push(false, m, false),
                    Err(e) => self.push(false, e, true),
                }
                return;
            }
            self.push(false, "Usage: /draw <x1,y1> <x2,y2> ...".to_string(), true);
            return;
        }
        if self.busy {
            return;
        }
        self.ask(ctx, text);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        // Another window taking the keyboard (an app we just started, a dialog)
        // drops the caret from the input box. Take it back on the way in.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focus_seen {
            self.want_focus = true;
        }
        self.focus_seen = focused;

        while let Ok(stats) = self.stats_rx.try_recv() {
            self.stats = stats;
        }
        while let Ok(chunk) = self.stream_rx.try_recv() {
            self.live.push_str(&chunk);
            self.speech_left.push_str(&chunk);
            self.speak_ready(false);
        }
        while let Ok(msg) = self.step_rx.try_recv() {
            let mut parts = msg.splitn(3, '\t');
            let kind = parts.next().unwrap_or("");
            let label = parts.next().unwrap_or("").to_string();
            let detail = parts.next().unwrap_or("").to_string();
            if kind == "C" {
                // A retry starts: drop half-streamed text from the failed try.
                self.live.clear();
                self.speech_left.clear();
            } else if kind == "S" {
                self.tool_busy = true;
                self.steps.push((label, None));
            } else if kind == "D" {
                self.tool_busy = false;
                if let Some(step) = self
                    .steps
                    .iter_mut()
                    .rev()
                    .find(|s| s.0 == label && s.1.is_none())
                {
                    step.1 = Some(detail);
                }
            }
        }
        while let Ok(reply) = self.reply_rx.try_recv() {
            self.busy = false;
            self.asking = false;
            self.tool_busy = false;
            self.live.clear();
            match reply {
                Ok(text) => {
                    if self.speech_on {
                        if self.spoke {
                            self.speak_ready(true);
                        } else {
                            self.speaker.say(&short_speech(&text, self.speech_full));
                        }
                    }
                    self.speech_left.clear();
                    self.spoke = false;
                    self.spoken_lines = 0;
                    self.push(false, text, false);
                }
                Err(error) => {
                    self.speech_left.clear();
                    self.spoke = false;
                    self.spoken_lines = 0;
                    self.push(false, error, true);
                }
            }
        }
        while let Ok(reply) = self.local_rx.try_recv() {
            self.busy = false;
            match reply {
                Ok(text) => self.push(false, text, false),
                Err(error) => self.push(false, error, true),
            }
        }
        while let Ok(reply) = self.brain_test_rx.try_recv() {
            self.brain_testing = false;
            self.brain_test = Some(match &reply {
                Ok(text) => Ok(self.scrub(text.clone())),
                Err(error) => Err(self.scrub(error.clone())),
            });
            match reply {
                Ok(text) => self.push(false, text, false),
                Err(error) => self.push(false, error, true),
            }
        }
        while let Ok(reply) = self.setup_rx.try_recv() {
            self.setup_running = false;
            self.setup_result = Some(reply.clone());
            match reply {
                Ok(text) => self.push(false, text, false),
                Err(error) => self.push(false, error, true),
            }
        }
        while let Ok(found) = self.local_scan_rx.try_recv() {
            self.on_local_found(found);
        }
        while let Ok(report) = self.self_test_rx.try_recv() {
            self.self_testing = false;
            self.self_test = Some(report);
        }
        while let Ok(result) = self.update_rx.try_recv() {
            self.update_checking = false;
            match result {
                Ok(Some(sha)) => {
                    self.update_available = Some(sha);
                    self.update_error = None;
                }
                Ok(None) => {
                    self.update_available = None;
                    self.update_checked = true;
                }
                Err(error) => self.update_error = Some(error),
            }
        }
        while let Ok(result) = self.update_dl_rx.try_recv() {
            self.update_downloading = false;
            match result {
                Ok(path) => self.update_ready = Some(path),
                Err(error) => self.update_error = Some(error),
            }
        }
        if let Some(path) = self.update_ready.take() {
            match update::install(&path) {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(error) => {
                    self.update_downloading = false;
                    self.update_error = Some(error);
                }
            }
        }
        while let Some(result) = self.stt.poll() {
            match self.stt_jobs.pop_front().unwrap_or(SttJob::Talk) {
                SttJob::Talk => self.on_heard(ctx, result),
                SttJob::Wake => self.on_wake(ctx, result),
            }
        }
    }

    /// Say the part of the reply that is already written, one sentence at a
    /// time, so the voice starts while the model is still writing. `all` also
    /// says a last piece that has no full stop yet.
    fn speak_ready(&mut self, all: bool) {
        if !self.speech_on {
            self.speech_left.clear();
            return;
        }
        while let Some(cut) = sentence_end(&self.speech_left, all) {
            let line: String = self.speech_left[..cut].to_string();
            self.speech_left = self.speech_left[cut..].to_string();
            if line.trim().chars().filter(|c| c.is_alphanumeric()).count() < 2 {
                continue;
            }
            // A short answer is said in full. A long one is not: the first
            // three sentences are enough out loud, and code, paths, URLs and
            // tables are never read.
            if !self.speech_full && self.spoken_lines >= SPOKEN_SENTENCES {
                self.speech_left.clear();
                break;
            }
            if !speakable(&line) {
                continue;
            }
            self.spoke = true;
            self.spoken_lines += 1;
            self.speaker.say(&line);
        }
    }

    /// A push-to-talk line: always a command for the brain.
    fn on_heard(&mut self, ctx: &egui::Context, result: Result<String, String>) {
        self.transcribing = false;
        match result {
            Ok(heard) => {
                if self.busy {
                    self.push(false, format!("(still thinking, so I ignored: {heard})"), true);
                } else {
                    self.ask(ctx, heard);
                }
            }
            Err(error) => self.push(false, error, true),
        }
    }

    /// A line heard by wake mode. It counts only when the wake phrase is in it.
    fn on_wake(&mut self, ctx: &egui::Context, result: Result<String, String>) {
        self.wake_busy = false;
        // A failed wake line is background noise, not an error to report.
        let Ok(heard) = result else {
            return;
        };
        let Some(command) = wake_command(&heard, &self.wake_phrase) else {
            return;
        };
        if self.busy {
            self.push(false, format!("(still thinking, so I ignored: {heard})"), true);
        } else if command.is_empty() {
            self.push(
                false,
                "Wake word heard. Say it again with your order in the same breath.".to_string(),
                false,
            );
        } else {
            self.ask(ctx, command);
        }
    }

    /// Push-to-talk: hold Ctrl+Space. Ctrl keeps the space out of the input box.
    /// The same hold works while another window has the keyboard.
    fn voice_keys(&mut self, ctx: &egui::Context) {
        let holding = ctx.input(|i| i.modifiers.ctrl && i.key_down(egui::Key::Space))
            || hotkey::talk_key_down();

        if holding && !self.listening && !self.busy && !self.transcribing {
            // Barge-in: the talk key silences the answer that is being spoken.
            self.speaker.stop();
            self.speech_left.clear();
            self.spoke = false;
            self.wake_from = None;
            self.wake_rolling = false;
            if self.mic.is_some() {
                if let Some(mic) = &self.mic {
                    mic.begin();
                }
                self.listening = true;
            } else if !self.mic_reported {
                self.mic_reported = true;
                let why = self
                    .mic_error
                    .clone()
                    .unwrap_or_else(|| "The microphone isn't ready.".to_string());
                self.push(false, why, true);
            }
        }

        if !holding && self.listening {
            self.listening = false;
            // Collect first, then decide: the mic borrow must end before the
            // transcript can be touched.
            let samples = self.mic.as_ref().map(|mic| mic.finish());
            if let Some(samples) = samples {
                if samples.len() < audio::MIN_SAMPLES {
                    self.push(
                        false,
                        "That was too short — hold Ctrl+Space while you speak.".to_string(),
                        true,
                    );
                } else if self.stt.submit(samples) {
                    self.transcribing = true;
                    self.stt_jobs.push_back(SttJob::Talk);
                } else {
                    self.push(false, "The speech worker stopped.".to_string(), true);
                }
            }
        }
    }

    /// Watch for the wake phrase while the console is idle.
    ///
    /// A short rolling buffer is always ready, so the words just before the
    /// trigger are not lost. When the level says someone spoke, the capture runs
    /// for `WAKE_WINDOW` and goes to the speech model like any other line.
    fn wake_tick(&mut self, ctx: &egui::Context) {
        if !self.wake_on
            || self.listening
            || self.busy
            || self.transcribing
            || self.wake_busy
        {
            return;
        }
        let Some(level) = self.mic.as_ref().map(|mic| mic.level()) else {
            return;
        };

        match self.wake_from {
            None => {
                if !self.wake_rolling {
                    if let Some(mic) = &self.mic {
                        mic.begin_wake(WAKE_ROLL);
                    }
                    self.wake_rolling = true;
                }
                if level > WAKE_LEVEL {
                    if let Some(mic) = &self.mic {
                        mic.begin();
                    }
                    self.wake_rolling = false;
                    self.wake_from = Some(Instant::now());
                }
            }
            Some(started) => {
                if started.elapsed() >= WAKE_WINDOW {
                    let samples = self.mic.as_ref().map(|mic| mic.finish());
                    self.wake_from = None;
                    if let Some(samples) = samples {
                        if samples.len() >= audio::MIN_SAMPLES && self.stt.submit(samples) {
                            self.stt_jobs.push_back(SttJob::Wake);
                            self.wake_busy = true;
                        }
                    }
                } else {
                    // Keep the window closing on time even if nothing else moves.
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            }
        }
    }

    fn mic_level(&self) -> f32 {
        self.mic.as_ref().map(|mic| mic.level()).unwrap_or(0.0)
    }

    fn status(&self) -> (&'static str, Color32) {
        if !self.stats.ready() {
            ("STARTING", DIM)
        } else if self.listening {
            ("LISTENING", CYAN)
        } else if self.transcribing {
            ("HEARING", AMBER)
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
                    ui.add(egui::Image::new((self.logo.id(), egui::vec2(24.0, 24.0))));
                    ui.add_space(6.0);
                    ui.label(RichText::new("J A R V I S").size(14.0).color(CYAN).monospace());
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("LOCAL CONSOLE · NATIVE")
                            .size(9.0)
                            .color(DIM)
                            .monospace(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if anim_button(
                            ui,
                            "HELP",
                            PANEL,
                            Color32::from_rgb(26, 44, 64),
                            DIM,
                            CYAN,
                        )
                        .clicked()
                        {
                            self.help_open = true;
                        }
                        ui.add_space(10.0);
                        let (dot, _) =
                            ui.allocate_exact_size(egui::vec2(9.0, 9.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.0, color);
                        ui.label(RichText::new(state).size(9.0).color(color).monospace());
                        if self.update_available.is_some() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("UPDATE READY")
                                    .size(9.0)
                                    .color(AMBER)
                                    .monospace(),
                            );
                        }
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
        let level = self.mic_level();
        let mic_reason = self.mic_error.as_deref().map(audio::describe_error);
        let mic_text = if self.mic.is_some() {
            format!("{:.0}%", level * 100.0)
        } else if let Some((short, _)) = &mic_reason {
            format!("unavailable · {short}")
        } else {
            "unavailable".to_string()
        };
        let model_name = self
            .stt
            .model()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("model")
            .to_string();
        let hearing = if !self.stt.model_installed() {
            "model missing".to_string()
        } else {
            format!("{model_name} · {}", self.stt.language())
        };

        let (piper_ok, piper_text) = tts::piper_status();
        let whisper_ok = self.stt.model_installed();
        let whisper_text = if whisper_ok {
            format!("Whisper ready · {model_name}")
        } else {
            "Whisper model missing".to_string()
        };
        let mic_ok = self.mic.is_some();
        let mic_check_text = if mic_ok {
            "Microphone ready".to_string()
        } else if let Some((short, hint)) = &mic_reason {
            format!("Mic: {short}. {hint}")
        } else {
            "Mic: not available.".to_string()
        };
        let brain_ok = self.brain.key.is_some() || !brain::needs_key(&self.brain.url);
        let all_ready = brain_ok && piper_ok && mic_ok && whisper_ok;
        let need_setup = !piper_ok || !whisper_ok;

        let mut save_brain = false;
        let mut test_brain = false;
        let mut remove_key = false;
        let mut run_setup = false;
        let mut retry_mic = false;
        let mut find_local = false;
        let mut run_self_test = false;
        let mut check_update = false;
        let mut start_update = false;
        let mut pick: Option<&'static str> = None;
        let mut pick_voice: Option<std::path::PathBuf> = None;
        let mut pick_speed: Option<f32> = None;

        egui::SidePanel::left("readout")
            .exact_width(270.0)
            .resizable(false)
            .frame(panel_frame(14.0))
            .show(ctx, |ui| {
                // The shortcut list lives in the HELP window now, so the whole
                // side panel is one scroll area and no text is cut off at the
                // bottom of a short window.
                let scroll_rect = ui.available_rect_before_wrap();
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(scroll_rect), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(scroll_rect.height())
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                // A short checklist on first start, until brain, voice and mic
                // are all in place.
                if !all_ready {
                    section_label(ui, "GET STARTED");
                    ui.add_space(4.0);
                    checklist_line(ui, brain_ok, "Set a brain and its key");
                    checklist_line(ui, piper_ok, "Pick the voice");
                    checklist_line(ui, mic_ok && whisper_ok, "Allow the mic");
                    ui.add_space(12.0);
                }

                // The brain sits at the top: it is the part you switch, so it
                // must stay in view when the window is short.
                section_label(ui, "BRAIN");
                ui.add_space(4.0);
                // One button per brain, so no command has to be remembered.
                ui.horizontal_wrapped(|ui| {
                    for provider in brain::PROVIDERS {
                        let here = self.brain.url == provider.url;
                        let button = egui::Button::new(
                            RichText::new(provider.label)
                                .size(10.0)
                                .monospace()
                                .color(if here { CYAN } else { TEXT }),
                        )
                        .small()
                        .fill(Color32::from_rgb(14, 30, 44))
                        .stroke(Stroke::new(1.0_f32, if here { CYAN } else { LINE }));
                        if ui.add(button).clicked() {
                            pick = Some(provider.name);
                        }
                    }
                });
                // Local brains that already answer on this machine: a click on
                // their button above picks one, or the start-up scan does it.
                ui.horizontal_wrapped(|ui| {
                    let (text, color) = match &self.local_found {
                        None => ("scanning for local brains…".to_string(), DIM),
                        Some(found) if found.is_empty() => {
                            ("no local brain on :11434 or :5001".to_string(), DIM)
                        }
                        Some(found) => {
                            let names: Vec<&str> = found
                                .iter()
                                .filter_map(|name| brain::provider(name))
                                .map(|provider| provider.label)
                                .collect();
                            (format!("running here: {}", names.join(", ")), CYAN)
                        }
                    };
                    ui.label(RichText::new(text).size(9.0).color(color));
                    if ui.small_button("Find local brains").clicked() {
                        find_local = true;
                    }
                });
                ui.label(
                    RichText::new(if self.brain.key.is_some() {
                        "a key is set"
                    } else {
                        "no key yet"
                    })
                    .size(9.5)
                    .color(DIM),
                );
                ui.add_space(4.0);
                field_label(ui, "URL");
                brain_field(ui, &mut self.brain_url_input, "http://127.0.0.1:5001/v1/chat/completions", false);
                field_label(ui, "MODEL");
                brain_field(ui, &mut self.brain_model_input, "model name", false);
                // The key belongs to the brain shown above. It is masked here,
                // entered only in this box, and never printed in the transcript.
                let key_label = match brain::PROVIDERS.iter().find(|p| p.url == self.brain.url)
                {
                    Some(provider) if !provider.key_env.is_empty() => {
                        format!("KEY · {}", provider.key_env)
                    }
                    Some(_) => "KEY (not needed)".to_string(),
                    None => "KEY (optional)".to_string(),
                };
                field_label(ui, &key_label);
                brain_field(ui, &mut self.brain_key_input, "paste the key here", true);
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Save brain").clicked() {
                        save_brain = true;
                    }
                    if ui
                        .add_enabled(!self.brain_testing, egui::Button::new("Test brain"))
                        .clicked()
                    {
                        test_brain = true;
                    }
                    // The key lives in Windows Credential Manager; this removes
                    // the entry for the brain shown above.
                    if ui
                        .add_enabled(
                            self.brain.key.is_some() || !self.brain_key_input.trim().is_empty(),
                            egui::Button::new("Remove key"),
                        )
                        .on_hover_text(
                            "Delete the saved key for this brain from Windows Credential Manager",
                        )
                        .clicked()
                    {
                        remove_key = true;
                    }
                });
                if self.brain_testing {
                    ui.label(RichText::new("Testing the brain…").size(9.5).color(DIM));
                } else if let Some(result) = &self.brain_test {
                    match result {
                        Ok(text) => {
                            ui.label(RichText::new(wrap_lines(text, 40)).size(9.5).color(CYAN));
                        }
                        Err(error) => {
                            ui.label(RichText::new(wrap_lines(error, 40)).size(9.5).color(AMBER));
                        }
                    }
                }

                ui.add_space(12.0);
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

                if !self.stats.gpus.is_empty() {
                    let gpu = self.stats.gpu_usage.clamp(0.0, 100.0);
                    meter(ui, "GPU", &format!("{gpu:.0}%"), gpu / 100.0);
                    if self.stats.vram_total > 0 {
                        let vram_used = self.stats.vram_used.min(self.stats.vram_total);
                        let used = vram_used as f32 / self.stats.vram_total as f32;
                        meter(
                            ui,
                            "VRAM",
                            &format!(
                                "{:.1} / {:.1} GB",
                                sys::gb(vram_used),
                                sys::gb(self.stats.vram_total)
                            ),
                            used.clamp(0.0, 1.0),
                        );
                    }
                }

                row(ui, "CORES", &self.stats.cores.to_string());
                row(ui, "UPTIME", &sys::uptime_text(self.stats.uptime));
                for disk in self.stats.disks.iter().take(3) {
                    let label = disk.mount.trim_end_matches('\\').to_string();
                    let used = sys::gb(disk.total.saturating_sub(disk.free));
                    row(ui, &label, &format!("{used:.0}/{:.0} GB", sys::gb(disk.total)));
                }
                if !self.stats.cpu_brand.is_empty() {
                    let brand = if self.stats.cpu_brand.chars().count() > 30 {
                        format!("{}…", self.stats.cpu_brand.chars().take(29).collect::<String>())
                    } else {
                        self.stats.cpu_brand.clone()
                    };
                    ui.label(RichText::new(brand).size(9.5).color(DIM))
                        .on_hover_text(self.stats.cpu_brand.clone());
                }

                ui.add_space(12.0);
                section_label(ui, "VOICE");
                ui.add_space(4.0);
                meter(ui, "MIC", &mic_text, if self.listening { level } else { 0.0 });
                row(ui, "HEAR", &hearing);
                let speak = if !self.speaker.available() {
                    "not supported here".to_string()
                } else if self.speech_on {
                    format!("{} · {:.2}x", self.speaker.label(), tts::speed())
                } else {
                    "muted".to_string()
                };
                row(ui, "SPEAK", &speak);
                if self.speaker.available() {
                    let label = if self.speech_on {
                        "Mute spoken replies"
                    } else {
                        "Unmute spoken replies"
                    };
                    if ui.button(label).clicked() {
                        self.speech_on = !self.speech_on;
                        self.settings.speech_on = self.speech_on;
                        self.settings.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.speech_full,
                            RichText::new("Read the whole long reply").size(9.5),
                        )
                        .on_hover_text(
                            "Off: the voice says only the first 3 sentences and skips code, paths and links.",
                        )
                        .changed()
                    {
                        self.settings.speech_full = self.speech_full;
                        self.settings.save();
                    }
                }
                // Voices found on disk: pick one here, no command or env var.
                if self.voices.len() > 1 {
                    field_label(ui, "VOICE");
                    let current = tts::current_voice().and_then(|path| {
                        path.file_stem()
                            .and_then(|s| s.to_str())
                            .map(str::to_string)
                    });
                    let current_name = current.as_deref().unwrap_or("voice");
                    let selected = self
                        .voices
                        .iter()
                        .find(|voice| voice.name == current_name)
                        .map(|voice| voice.label.clone())
                        .unwrap_or_else(|| current_name.to_string());
                    egui::ComboBox::from_id_salt("voice-picker")
                        .selected_text(RichText::new(selected).size(10.0).color(TEXT))
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            for voice in &self.voices {
                                let here = voice.name == current_name;
                                if ui
                                    .selectable_label(here, RichText::new(&voice.label).size(10.5))
                                    .clicked()
                                    && !here
                                {
                                    pick_voice = Some(voice.path.clone());
                                }
                            }
                        });
                    // Voices can appear after the window opened, for example
                    // when JARVIS_PIPER_DIR is set or a model is copied in.
                    if ui.small_button("Rescan voices").clicked() {
                        self.voices = tts::voices();
                    }
                }
                // Speed as two buttons: less is faster, like /speed.
                field_label(ui, "SPEED");
                ui.horizontal(|ui| {
                    let speed = tts::speed();
                    ui.label(
                        RichText::new(format!("{speed:.2}x"))
                            .size(10.5)
                            .color(TEXT)
                            .monospace(),
                    );
                    if ui.small_button("Faster").clicked() {
                        pick_speed = Some((speed - 0.05).max(0.5));
                    }
                    if ui.small_button("Slower").clicked() {
                        pick_speed = Some((speed + 0.05).min(1.5));
                    }
                    ui.label(RichText::new("less is faster").size(9.0).color(DIM));
                });
                // One place to see what is missing and fetch it, no commands.
                ui.add_space(4.0);
                if ui
                    .small_button(if self.voice_check_open {
                        "Hide voice & mic check"
                    } else {
                        "Check voice & mic"
                    })
                    .clicked()
                {
                    self.voice_check_open = !self.voice_check_open;
                }
                if self.voice_check_open {
                    ui.add_space(2.0);
                    check_line(ui, piper_ok, &piper_text);
                    check_line(ui, whisper_ok, &whisper_text);
                    check_line(ui, mic_ok, &mic_check_text);
                    ui.label(
                        RichText::new(
                            "Voice sounds robotic? Pick a warmer voice in PowerShell:\npowershell -ExecutionPolicy Bypass -File native\\setup-voice.ps1 -Voice en_GB-northern_english_male",
                        )
                        .size(8.5)
                        .color(DIM),
                    );
                    if !mic_ok && ui.small_button("Retry mic").clicked() {
                        retry_mic = true;
                    }
                    if need_setup {
                        if self.setup_running {
                            ui.label(
                                RichText::new("Downloading voice and mic files…")
                                    .size(9.5)
                                    .color(AMBER),
                            );
                        } else if ui.button("Run setup").clicked() {
                            run_setup = true;
                        }
                    }
                    if let Some(result) = &self.setup_result {
                        match result {
                            Ok(text) => {
                                ui.label(RichText::new(wrap_lines(text, 40)).size(9.5).color(CYAN));
                            }
                            Err(error) => {
                                ui.label(RichText::new(wrap_lines(error, 40)).size(9.5).color(AMBER));
                            }
                        }
                    }
                    ui.add_space(2.0);
                    if ui
                        .add_enabled(!self.self_testing, egui::Button::new("Run self-test"))
                        .on_hover_text(
                            "Checks brain, voice, mic and hearing, and saves the report to self-test.txt",
                        )
                        .clicked()
                    {
                        run_self_test = true;
                    }
                    if self.self_testing {
                        ui.label(RichText::new("Running self-test…").size(9.5).color(DIM));
                    }
                    if let Some(report) = &self.self_test {
                        for line in report.lines() {
                            let color = if line.contains("MISSING") { AMBER } else { DIM };
                            ui.label(
                                RichText::new(wrap_lines(line, 40))
                                    .size(8.5)
                                    .color(color)
                                    .monospace(),
                            );
                        }
                    }
                }

                ui.add_space(12.0);
                section_label(ui, "MEMORY");
                ui.add_space(4.0);
                row(ui, "FACTS", &memory::count().to_string());
                if ui
                    .small_button(if self.facts_open { "Hide facts" } else { "Show facts" })
                    .clicked()
                {
                    self.facts_open = !self.facts_open;
                }
                for fact in memory::recent(2) {
                    let line = if fact.chars().count() > 30 {
                        format!("{}…", fact.chars().take(29).collect::<String>())
                    } else {
                        fact.clone()
                    };
                    ui.label(RichText::new(line).size(10.0).color(DIM));
                }

                ui.add_space(12.0);
                section_label(ui, "APP");
                ui.add_space(4.0);
                row(ui, "BUILD", &update::label());
                if self.update_downloading {
                    ui.label(RichText::new("Downloading the update…").size(9.5).color(AMBER));
                } else if let Some(sha) = &self.update_available {
                    let short: String = sha.chars().take(7).collect();
                    ui.label(
                        RichText::new(format!("New build {short} is ready."))
                            .size(9.5)
                            .color(CYAN),
                    );
                    if ui.button("Update now").clicked() {
                        start_update = true;
                    }
                } else if self.update_checking {
                    ui.label(RichText::new("Checking for updates…").size(9.5).color(DIM));
                } else if let Some(error) = &self.update_error {
                    ui.label(RichText::new(wrap_lines(error, 34)).size(9.5).color(AMBER));
                } else if self.update_checked {
                    ui.label(RichText::new("JARVIS is up to date.").size(9.5).color(DIM));
                }
                if !self.update_checking
                    && !self.update_downloading
                    && self.update_available.is_none()
                    && ui.small_button("Check for updates").clicked()
                {
                    check_update = true;
                }

                    });
                });
            });

        if let Some(name) = pick {
            if let Some(provider) = brain::provider(name) {
                self.switch_brain(provider, None);
            }
        }
        if let Some(path) = pick_voice {
            // Saved, so the choice holds after a restart; the warm Piper takes
            // the new voice on the next sentence.
            tts::set_voice(Some(path.clone()));
            self.settings.voice = Some(path.to_string_lossy().to_string());
            self.settings.save();
        }
        if let Some(speed) = pick_speed {
            let set = tts::set_speed(speed);
            self.settings.speed = Some(set);
            self.settings.save();
        }
        if test_brain {
            self.test_brain(ctx);
        }
        if run_setup {
            self.run_setup(ctx);
        }
        if find_local {
            self.find_local(ctx);
        }
        if retry_mic {
            self.retry_mic();
        }
        if remove_key {
            self.remove_key();
        }
        if run_self_test {
            self.run_self_test(ctx);
        }
        if check_update {
            self.check_update(ctx);
        }
        if start_update {
            self.start_update(ctx);
        }
        if save_brain {
            self.apply_brain();
            let key = if self.brain.key.is_some() {
                "The key is saved for this brain and stays hidden."
            } else {
                "No key is set."
            };
            self.push(
                false,
                format!("Brain saved: {}. {key}", self.brain.display()),
                false,
            );
        }
    }

    /// Try the microphone again after it failed to open, without a restart.
    fn retry_mic(&mut self) {
        match audio::Mic::open() {
            Ok(mic) => {
                self.mic = Some(mic);
                self.mic_error = None;
                self.mic_reported = false;
                self.push(false, "Microphone is ready now.".to_string(), false);
            }
            Err(error) => {
                self.mic = None;
                self.mic_error = Some(error.clone());
                let (short, hint) = audio::describe_error(&error);
                self.push(
                    false,
                    format!("Microphone still unavailable ({short}). {hint}\n{error}"),
                    true,
                );
            }
        }
    }

    /// Delete the saved key for the current brain from Windows Credential
    /// Manager, and clear the field.
    fn remove_key(&mut self) {
        let url = self.brain.url.clone();
        let had = self.settings.key_for(&url).is_some()
            || !self.brain_key_input.trim().is_empty()
            || self.brain.key.is_some();
        self.settings.set_key(&url, None);
        self.brain.key = None;
        self.brain_key_input.clear();
        self.brain_test = None;
        self.settings.save();
        if had {
            self.push(
                false,
                format!(
                    "Key removed for {}. It is deleted from Windows Credential Manager.",
                    self.brain.display()
                ),
                false,
            );
        } else {
            self.push(false, "No key was saved for this brain.".to_string(), false);
        }
    }

    /// Scan for local brains again.
    fn find_local(&mut self, ctx: &egui::Context) {
        self.local_found = None;
        let tx = self.local_scan_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found = brain::detect_local();
            let _ = tx.send(found);
            ctx.request_repaint();
        });
    }

    /// A local scan finished. On a first run with no saved or environment
    /// address, the first local brain found is picked, so no URL or key has to
    /// be typed.
    fn on_local_found(&mut self, found: Vec<&'static str>) {
        let first_scan = !self.auto_picked;
        self.local_found = Some(found.clone());
        if !first_scan {
            return;
        }
        self.auto_picked = true;
        if self.settings.llm_url.is_some() || std::env::var("JARVIS_LLM_URL").is_ok() {
            return;
        }
        let Some(provider) = found.first().and_then(|name| brain::provider(name)) else {
            return;
        };
        self.brain.url = provider.url.to_string();
        self.brain.model = provider.model.to_string();
        self.brain.key = None;
        self.brain_url_input = self.brain.url.clone();
        self.brain_model_input = self.brain.model.clone();
        self.brain_key_input.clear();
        self.push(
            false,
            format!(
                "Found a local brain: {}. The panel is set to {} — click Save brain to keep it.",
                provider.note, provider.label
            ),
            false,
        );
    }

    /// Run the self-test on a worker thread; the report arrives through
    /// `self_test_rx` and is also written to self-test.txt.
    fn run_self_test(&mut self, ctx: &egui::Context) {
        if self.self_testing {
            return;
        }
        self.self_testing = true;
        let url = self.brain.url.clone();
        let model = self.brain.model.clone();
        let key = self.brain.key.clone();
        let mic = match (&self.mic, &self.mic_error) {
            (Some(_), _) => Ok(()),
            (None, Some(error)) => Err(error.clone()),
            (None, None) => Err("No microphone was found on this PC.".to_string()),
        };
        let tx = self.self_test_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let report = selftest::run(
                selftest::BrainCheck {
                    url: &url,
                    model: &model,
                    key: key.as_deref(),
                },
                mic,
            );
            let _ = tx.send(report);
            ctx.request_repaint();
        });
    }

    /// Ask GitHub for the newest build on main, in the background.
    fn check_update(&mut self, ctx: &egui::Context) {
        if self.update_checking || self.update_downloading {
            return;
        }
        self.update_checking = true;
        self.update_checked = false;
        self.update_error = None;
        let tx = self.update_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = update::check();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Download the new exe in the background; `poll` swaps it in when it lands.
    fn start_update(&mut self, ctx: &egui::Context) {
        if self.update_downloading {
            return;
        }
        self.update_downloading = true;
        self.update_error = None;
        let tx = self.update_dl_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = update::download();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Open or quit from the tray icon.
    fn tray_commands(&mut self, ctx: &egui::Context) {
        while let Some(command) = tray::take_command() {
            match command {
                tray::Command::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                tray::Command::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Remember the window rect while it is moved or resized. The file is
    /// written once the rect has held still for a moment, so a drag does not
    /// write it on every frame.
    fn track_window(&mut self, ctx: &egui::Context) {
        let rect =
            ctx.input(
                |i| match (i.viewport().outer_rect, i.viewport().inner_rect) {
                    (Some(outer), Some(inner)) => Some(store::WindowRect {
                        x: outer.min.x,
                        y: outer.min.y,
                        w: inner.width(),
                        h: inner.height(),
                    }),
                    _ => None,
                },
            );
        let Some(rect) = rect else { return };
        self.window_rect = Some(rect);
        if self.settings.window == Some(rect) {
            self.window_dirty_since = None;
            return;
        }
        match self.window_dirty_since {
            Some(since) if since.elapsed() >= Duration::from_millis(600) => {
                self.settings.window = Some(rect);
                self.settings.save();
                self.window_dirty_since = None;
            }
            Some(_) => {}
            None => self.window_dirty_since = Some(Instant::now()),
        }
    }

    /// Save the last window rect on exit.
    /// The FACTS window: every saved fact, opened and closed with the button
    /// in the MEMORY section. Its close cross and the button do the same thing.
    fn facts_window(&mut self, ctx: &egui::Context) {
        if !self.facts_open {
            return;
        }
        let mut open = true;
        // Result of an edit, remove or add, shown in the window and the transcript.
        let mut note: Option<String> = None;
        egui::Window::new("FACTS")
            .fade_in(true)
            .open(&mut open)
            .default_width(440.0)
            .default_height(330.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                let facts = memory::all();
                if facts.is_empty() {
                    ui.label(
                        RichText::new("No facts yet. Use /remember <fact> or just ask JARVIS to remember.")
                            .size(10.0)
                            .color(DIM),
                    );
                } else {
                    ui.label(
                        RichText::new("Check a fact, fix it, or remove it.")
                            .size(9.0)
                            .color(DIM),
                    );
                    ui.add_space(3.0);
                    egui::ScrollArea::vertical()
                        .max_height(210.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (index, fact) in facts.iter().enumerate() {
                                let editing = matches!(self.fact_edit, Some((i, _)) if i == index);
                                if editing {
                                    let mut save = false;
                                    let mut cancel = false;
                                    ui.horizontal(|ui| {
                                        if let Some((_, text)) = self.fact_edit.as_mut() {
                                            let field = ui.add(
                                                egui::TextEdit::singleline(text)
                                                    .desired_width(250.0)
                                                    .font(egui::FontId::proportional(11.0))
                                                    .text_color(TEXT),
                                            );
                                            if field.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                save = true;
                                            }
                                        }
                                        if ui.small_button("Save").clicked() {
                                            save = true;
                                        }
                                        if ui.small_button("Cancel").clicked() {
                                            cancel = true;
                                        }
                                    });
                                    if save {
                                        if let Some((i, text)) = self.fact_edit.take() {
                                            note = Some(memory::edit(i, &text));
                                        }
                                    } else if cancel {
                                        self.fact_edit = None;
                                    }
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("· {fact}")).size(10.5).color(TEXT),
                                        );
                                        if ui.small_button("Edit").clicked() {
                                            self.fact_edit = Some((index, fact.clone()));
                                        }
                                        if ui.small_button("Remove").clicked() {
                                            if matches!(self.fact_edit, Some((i, _)) if i == index) {
                                                self.fact_edit = None;
                                            }
                                            note = Some(memory::remove(index));
                                        }
                                    });
                                }
                                ui.add_space(2.0);
                            }
                        });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.fact_new)
                            .hint_text("Add a fact…")
                            .desired_width(280.0)
                            .font(egui::FontId::proportional(11.0))
                            .text_color(TEXT),
                    );
                    let enter = field.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (enter || ui.small_button("Add").clicked()) && !self.fact_new.trim().is_empty() {
                        note = Some(memory::remember(&self.fact_new));
                        self.fact_new.clear();
                    }
                });
                if let Some(text) = &note {
                    ui.label(RichText::new(wrap_lines(text, 48)).size(9.0).color(DIM));
                }
            });
        if let Some(text) = note {
            self.push(false, text, false);
        }
        if !open {
            self.facts_open = false;
        }
    }

    /// The HELP window: the shortcut list that used to sit at the bottom of
    /// the side panel. The Help button opens it, and its cross closes it.
    fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            return;
        }
        let mut open = true;
        egui::Window::new("HELP")
            .fade_in(true)
            .open(&mut open)
            .default_width(420.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                let rows: [(&str, &str); 17] = [
                    ("Ctrl+Space", "talk into the mic"),
                    ("/look", "read the screen"),
                    ("/status", "show what is ready"),
                    ("/speed", "change the voice speed"),
                    ("/brain", "show or set the brain"),
                    ("/search", "search the web"),
                    ("/weather", "show the weather"),
                    ("/app", "open a program"),
                    ("/ls", "list files"),
                    ("/cp", "copy a file"),
                    ("/cut", "move a file"),
                    ("/read", "read a file"),
                    ("/write", "write a file"),
                    ("/remember", "save a fact"),
                    ("/remind", "set a reminder"),
                    ("/export", "save the chat to a file"),
                    ("ENTER / ESC", "send a line / quit"),
                ];
                ui.label(
                    RichText::new("Type a command, or hold Ctrl+Space and speak.")
                        .size(10.0)
                        .color(DIM),
                );
                ui.add_space(6.0);
                egui::Grid::new("help-rows")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        for (command, what) in rows {
                            ui.label(RichText::new(command).size(10.0).color(CYAN).monospace());
                            ui.label(RichText::new(what).size(10.0).color(TEXT));
                            ui.end_row();
                        }
                    });
            });
        if !open {
            self.help_open = false;
        }
    }

    fn save_window(&mut self) {
        if let Some(rect) = self.window_rect {
            if self.settings.window != Some(rect) {
                self.settings.window = Some(rect);
                self.settings.save();
            }
        }
    }

    /// Send one small line to the brain with the values in the panel, without
    /// saving them, so a new key or model can be checked first.
    fn test_brain(&mut self, ctx: &egui::Context) {
        let clean = |text: &str| {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        let url = clean(&self.brain_url_input).unwrap_or_else(|| self.brain.url.clone());
        let model = clean(&self.brain_model_input).unwrap_or_else(|| self.brain.model.clone());
        // An empty key box on the current brain means the key it already uses.
        let key = clean(&self.brain_key_input)
            .or_else(|| (url == self.brain.url).then(|| self.brain.key.clone()).flatten());
        self.brain_testing = true;
        self.brain_test = None;
        let tx = self.brain_test_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = brain::ping(&url, &model, key.as_deref());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Download what is missing for speech: Piper when it is absent, Whisper
    /// when its model file is absent.
    fn run_setup(&mut self, ctx: &egui::Context) {
        if self.setup_running {
            return;
        }
        let need_whisper = !self.stt.model_installed();
        let (piper_ok, _) = tts::piper_status();
        let need_piper = !piper_ok;
        if !need_whisper && !need_piper {
            self.push(
                false,
                "The voice and mic files are already installed.".to_string(),
                false,
            );
            return;
        }
        self.setup_running = true;
        self.setup_result = None;
        setup::run(need_whisper, need_piper, self.setup_tx.clone(), ctx.clone());
    }

    /// Point the console at one of the known brains, keeping the model a cloud
    /// provider is started on and saving the choice for the next run.
    fn switch_brain(&mut self, provider: &brain::Provider, model: Option<String>) {
        self.brain.url = provider.url.to_string();
        self.brain.model = model.unwrap_or_else(|| provider.model.to_string());
        // Each brain keeps its own key, so switching never sends one to another:
        // the saved key for this address, or the environment key when the
        // environment points at this same address.
        self.brain.key = self.settings.key_for(&self.brain.url).or_else(|| {
            let env = brain::LlmConfig::from_env();
            (env.url == self.brain.url).then_some(env.key).flatten()
        });
        self.settings.llm_url = Some(self.brain.url.clone());
        self.settings.llm_model = Some(self.brain.model.clone());
        self.settings.save();
        self.brain_url_input = self.brain.url.clone();
        self.brain_model_input = self.brain.model.clone();
        self.brain_key_input = self.brain.key.clone().unwrap_or_default();
    }

    /// Take the three fields from the side panel, use them at once, and save
    /// them. An empty field falls back to the environment the app started with
    /// (`JARVIS_LLM_URL`, `JARVIS_LLM_MODEL`, `JARVIS_LLM_KEY`), so clearing a
    /// box never leaves an old value hidden behind it.
    fn apply_brain(&mut self) {
        let env = brain::LlmConfig::from_env();
        let clean = |text: &str| {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        let (url, model, key) = (
            clean(&self.brain_url_input),
            clean(&self.brain_model_input),
            clean(&self.brain_key_input),
        );

        let old_url = self.brain.url.clone();
        self.brain.url = url.clone().unwrap_or_else(|| env.url.clone());
        self.brain.model = model.clone().unwrap_or(env.model);
        self.settings.set_key(&self.brain.url, key.clone());
        // A key saved for an old custom address is stale once the address
        // changes. Known providers keep their own keys, so switching between
        // them never loses one.
        if old_url != self.brain.url
            && self.settings.key_for(&old_url).is_some()
            && !is_known_provider(&old_url)
        {
            self.settings.set_key(&old_url, None);
        }
        self.brain.key = key.or_else(|| (self.brain.url == env.url).then_some(env.key).flatten());
        self.settings.llm_url = url;
        self.settings.llm_model = model;
        self.settings.save();

        // Show what is really in use, not what was typed.
        self.brain_url_input = self.brain.url.clone();
        self.brain_model_input = self.brain.model.clone();
        self.brain_key_input = self.brain.key.clone().unwrap_or_default();
    }

    /// Returns true when the user pressed ENTER with text to send.
    fn composer(&mut self, ctx: &egui::Context) -> bool {
        let mut submit = false;
        let mut want_stop = false;
        // Dots after "thinking" or "tools" blink, so it is clear that work goes on.
        let blink = ((ctx.input(|i| i.time) * 2.5) as usize) % 4;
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
                            ui.label(RichText::new(rtl::visual(&turn.text)).size(13.0).color(TEXT));
                            ui.add_space(6.0);
                        }
                        // The tool chain: one line per tool call of this answer,
                        // with a tick when the call is done.
                        if !self.steps.is_empty() {
                            ui.label(RichText::new("TOOL CHAIN").size(8.5).color(DIM).monospace());
                            for (label, detail) in &self.steps {
                                let (mark, color) = if detail.is_some() {
                                    ("✓", DIM)
                                } else {
                                    ("…", CYAN)
                                };
                                let text = match detail {
                                    Some(d) if !d.is_empty() => {
                                        format!("{mark} {label}  →  {d}")
                                    }
                                    _ => format!("{mark} {label}"),
                                };
                                ui.label(RichText::new(text).size(10.0).color(color).monospace());
                            }
                            ui.add_space(4.0);
                        }
                        if !self.live.is_empty() {
                            ui.label(RichText::new("JARVIS").size(9.0).color(CYAN).monospace());
                            ui.label(RichText::new(rtl::visual(&self.live)).size(13.0).color(TEXT));
                            ui.add_space(6.0);
                        }
                        if self.busy || self.transcribing {
                            let what = if self.tool_busy { "tools" } else { "thinking" };
                            ui.label(
                                RichText::new(format!("{what}{}", ".".repeat(1 + blink)))
                                    .size(10.5)
                                    .color(DIM)
                                    .monospace(),
                            );
                        }
                    });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("▸").size(14.0).color(CYAN));
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .hint_text(if self.listening {
                                "listening — let go of Ctrl+Space"
                            } else if self.transcribing {
                                "turning your voice into text…"
                            } else if self.busy {
                                "waiting on the brain…"
                            } else {
                                "type, then ENTER"
                            })
                            .desired_width(
                                (ui.available_width() - if self.asking { 66.0 } else { 0.0 }).max(80.0),
                            )
                            .text_color(TEXT)
                            .font(egui::FontId::proportional(14.0)),
                    );

                    if self.want_focus {
                        field.request_focus();
                        self.want_focus = false;
                    }

                    // The one place ENTER means "send": the text field owns the
                    // key. Re-focus straight away so the next line can be typed
                    // without clicking the box again.
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if enter && (field.has_focus() || field.lost_focus()) {
                        field.request_focus();
                        submit = true;
                    }
                    if self.asking
                        && anim_button(
                            ui,
                            "STOP",
                            Color32::from_rgb(48, 26, 8),
                            Color32::from_rgb(96, 52, 14),
                            AMBER,
                            Color32::from_rgb(255, 226, 176),
                        )
                        .on_hover_text("Stop the answer and leave the tool chain.")
                        .clicked()
                    {
                        want_stop = true;
                    }
                });
            });
        if want_stop {
            self.stop();
        }
        submit
    }
}

impl eframe::App for Jarvis {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // eframe puts the system theme on the first frame, and that would bring
        // the light widget fills back. Restore the dark console style instead.
        if !ctx.style().visuals.dark_mode {
            install_style(ctx);
        }
        self.poll(ctx);
        // Keep repainting while an answer runs, so Windows does not mark the
        // window as "not responding" during a long brain request.
        if self.busy || self.asking || self.transcribing {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.tray_commands(ctx);
        self.voice_keys(ctx);
        self.wake_tick(ctx);

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        self.top_bar(ctx);
        self.readout(ctx);
        self.facts_window(ctx);
        self.help_window(ctx);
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
                let level = self.mic_level();

                // Listening stays cyan; thinking goes amber.
                let accent = if self.busy || self.transcribing {
                    AMBER
                } else {
                    CYAN
                };
                let energy = if self.listening {
                    (level * 1.4).clamp(0.25, 1.0)
                } else if self.busy || self.transcribing {
                    let base = 0.70 + 0.30 * (time * 3.0).sin() as f32;
                    if self.tool_busy {
                        (base + 0.15).min(1.0)
                    } else {
                        base
                    }
                } else {
                    0.05 + 0.05 * (time * 0.9).sin() as f32
                };
                let label = if self.listening {
                    "LISTENING"
                } else if self.transcribing {
                    "HEARING"
                } else if self.busy {
                    if self.tool_busy {
                        "TOOL CALL"
                    } else {
                        "PROCESSING"
                    }
                } else if self.stats.ready() {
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
                        label,
                    },
                );
            });

        self.track_window(ctx);

        // Animate; egui repaints on input anyway.
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_window();
        tray::shutdown();
    }
}

/// Add a Windows font with Persian/Arabic glyphs as a fallback, so Persian
/// words draw as letters and not as empty squares. The default egui fonts
/// have no Arabic glyphs.
fn install_fonts(ctx: &egui::Context) {
    for name in ["tahoma.ttf", "segoeui.ttf", "arial.ttf"] {
        let path = std::path::Path::new("C:/Windows/Fonts").join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts
                .font_data
                .insert("persian".to_owned(), egui::FontData::from_owned(bytes));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("persian".to_owned());
            }
            ctx.set_fonts(fonts);
            return;
        }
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

    // Every widget is dark here: a light button or input box looks like a hole
    // in the console, and the light text on it cannot be read.
    style.visuals.dark_mode = true;
    let ink = Stroke::new(1.0_f32, TEXT);
    let dark = Color32::from_rgb(10, 22, 34);
    let lift = Color32::from_rgb(18, 38, 54);
    let press = Color32::from_rgb(20, 60, 80);

    style.visuals.widgets.noninteractive.bg_fill = dark;
    style.visuals.widgets.noninteractive.weak_bg_fill = dark;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, DIM);

    style.visuals.widgets.inactive.bg_fill = dark;
    style.visuals.widgets.inactive.weak_bg_fill = dark;
    style.visuals.widgets.inactive.fg_stroke = ink;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);

    style.visuals.widgets.hovered.bg_fill = lift;
    style.visuals.widgets.hovered.weak_bg_fill = lift;
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, CYAN);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CYAN);

    style.visuals.widgets.active.bg_fill = press;
    style.visuals.widgets.active.weak_bg_fill = press;
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, CYAN);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, CYAN);

    style.visuals.widgets.open.bg_fill = lift;
    style.visuals.widgets.open.weak_bg_fill = lift;
    style.visuals.widgets.open.fg_stroke = ink;

    style.visuals.extreme_bg_color = dark;
    style.visuals.faint_bg_color = Color32::from_rgb(13, 26, 39);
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

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(8.5).color(DIM).monospace());
}

/// One brain setting box: URL, model or key.
fn brain_field(ui: &mut egui::Ui, value: &mut String, hint: &str, secret: bool) {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .password(secret)
            .desired_width(f32::INFINITY)
            .text_color(TEXT)
            .font(egui::FontId::monospace(10.0)),
    );
}

/// Label and value on one line, no bar. A value too long for the column is cut
/// and marked; hover shows the whole value.
fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    let room = 40usize.saturating_sub(label.chars().count() + 1);
    let full = value.to_string();
    let shown = if value.chars().count() > room {
        format!("{}…", value.chars().take(room.saturating_sub(1)).collect::<String>())
    } else {
        full.clone()
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(9.5).color(DIM).monospace());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(&shown).size(9.5).color(TEXT).monospace())
                .on_hover_text(full);
        });
    });
}

/// One line of the first-run checklist.
fn checklist_line(ui: &mut egui::Ui, done: bool, text: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(if done { "DONE" } else { "TODO" })
                .size(8.5)
                .monospace()
                .color(if done { CYAN } else { AMBER }),
        );
        ui.label(
            RichText::new(text)
                .size(9.5)
                .color(if done { DIM } else { TEXT }),
        );
    });
}

/// One line of the voice and mic check. The text is wrapped to the narrow
/// panel by hand, so a long reason or hint never runs off the edge.
fn check_line(ui: &mut egui::Ui, ok: bool, text: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(if ok { "OK" } else { "MISSING" })
                .size(8.5)
                .monospace()
                .color(if ok { CYAN } else { AMBER }),
        );
        ui.label(
            RichText::new(wrap_lines(text, 34))
                .size(9.5)
                .color(if ok { DIM } else { TEXT }),
        );
    });
}

/// Break text into lines of at most `width` characters at word gaps, so a long
/// message fits the narrow side panel without running off its edge. Existing
/// line breaks are kept, and a word longer than `width` is cut.
fn wrap_lines(text: &str, width: usize) -> String {
    let width = width.max(8);
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let mut line = String::new();
        let mut len = 0usize;
        for word in raw.split_whitespace() {
            let wlen = word.chars().count();
            if wlen > width {
                if len > 0 {
                    out.push(std::mem::take(&mut line));
                    len = 0;
                }
                for ch in word.chars() {
                    line.push(ch);
                    len += 1;
                    if len == width {
                        out.push(std::mem::take(&mut line));
                        len = 0;
                    }
                }
                continue;
            }
            if len > 0 && len + 1 + wlen > width {
                out.push(std::mem::take(&mut line));
                len = 0;
            }
            if len > 0 {
                line.push(' ');
                len += 1;
            }
            line.push_str(word);
            len += wlen;
        }
        out.push(line);
    }
    out.join("\n")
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

/// How many sentences of a long reply the voice says when short speech is on.
const SPOKEN_SENTENCES: usize = 3;

/// Code, paths and URLs read aloud are noise, so those lines are skipped.
fn speakable(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || t.len() > 400 {
        return false;
    }
    !(t.contains("://")
        || t.contains('\\')
        || t.contains('{')
        || t.contains('}')
        || t.contains('|')
        || t.contains("```"))
}

/// What is read out when the reply was not streamed sentence by sentence: the
/// first few speakable sentences, or all of it when full speech is on.
fn short_speech(text: &str, full: bool) -> String {
    if full {
        return text.to_string();
    }
    let mut out = String::new();
    let mut left = text.to_string();
    let mut said = 0;
    while said < SPOKEN_SENTENCES && !left.trim().is_empty() {
        let Some(cut) = sentence_end(&left, true) else {
            break;
        };
        let line: String = left[..cut].to_string();
        left = left[cut..].to_string();
        if line.trim().chars().filter(|c| c.is_alphanumeric()).count() < 2 {
            continue;
        }
        if !speakable(&line) {
            continue;
        }
        out.push_str(line.trim());
        out.push(' ');
        said += 1;
    }
    out.trim().to_string()
}

/// Where the next sentence ends, as a byte index just past its punctuation.
/// A sentence needs two real words before it, so a lone "Ok." is not split off.
/// One long run with no full stop is cut at a word so the voice does not wait.
fn sentence_end(text: &str, all: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    for (i, ch) in text.char_indices() {
        if !matches!(ch, '.' | '!' | '?' | '…' | '\n') {
            continue;
        }
        if text[..i].split_whitespace().count() < 2 {
            continue;
        }
        match bytes.get(i + ch.len_utf8()).copied() {
            None => return all.then_some(text.len()),
            Some(b' ') | Some(b'\n') | Some(b'"') | Some(b')') => return Some(i + ch.len_utf8()),
            _ => {}
        }
    }
    if all {
        return Some(text.len());
    }
    if text.chars().count() > 140 {
        return text.rfind(' ').map(|i| i + 1);
    }
    None
}

/// The brain the app starts on: the environment first, then the saved choice,
/// and the saved key for that exact address.
fn loaded_brain(settings: &store::Settings) -> brain::LlmConfig {
    let env = brain::LlmConfig::from_env();
    let mut brain = brain::LlmConfig {
        url: settings.llm_url.clone().unwrap_or_else(|| env.url.clone()),
        model: settings.llm_model.clone().unwrap_or_else(|| env.model.clone()),
        key: None,
    };
    // The environment key belongs to the environment address only.
    if brain.url == env.url {
        brain.key = env.key;
    }
    if let Some(key) = settings.key_for(&brain.url) {
        brain.key = Some(key);
    }
    brain
}

/// True when the address is one of the known brain buttons.
fn is_known_provider(url: &str) -> bool {
    brain::PROVIDERS.iter().any(|provider| provider.url == url)
}

/// The size of the whole desktop, so a restored window is kept on screen.
#[cfg(windows)]
fn screen_bounds() -> (f32, f32) {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    // SM_CXVIRTUALSCREEN = 78, SM_CYVIRTUALSCREEN = 79.
    let w = unsafe { GetSystemMetrics(78) };
    let h = unsafe { GetSystemMetrics(79) };
    if w > 0 && h > 0 {
        (w as f32, h as f32)
    } else {
        (1920.0, 1080.0)
    }
}

#[cfg(not(windows))]
fn screen_bounds() -> (f32, f32) {
    (1920.0, 1080.0)
}

/// Keep a saved window on the visible desktop: a monitor that was removed
/// must not leave the window where it cannot be seen.
fn clamp_window(rect: store::WindowRect) -> (f32, f32, f32, f32) {
    let (width, height) = screen_bounds();
    let w = rect.w.clamp(900.0, width.max(900.0));
    let h = rect.h.clamp(620.0, height.max(620.0));
    let x = rect.x.clamp(0.0, (width - w).max(0.0));
    let y = rect.y.clamp(0.0, (height - h).max(0.0));
    (x, y, w, h)
}

/// Apply the saved voice and speed, so the command-line checks show and use the
/// same voice as the window.
fn apply_saved_voice(settings: &store::Settings) {
    if let Some(speed) = settings.speed {
        tts::set_speed(speed);
    }
    if let Some(voice) = &settings.voice {
        tts::set_voice(Some(std::path::PathBuf::from(voice)));
    }
}

fn main() -> eframe::Result<()> {
    // Asked for the voice readout only: print it and never open the window.
    if std::env::args().skip(1).any(|arg| arg == "--voice-check") {
        apply_saved_voice(&store::Settings::load());
        println!("{}", tts::report());
        return Ok(());
    }

    // List every voice the panel can pick, with its path, then exit.
    if std::env::args().skip(1).any(|arg| arg == "--voice-list") {
        apply_saved_voice(&store::Settings::load());
        for voice in tts::voices() {
            println!(
                "{} — {} [{}]",
                voice.label,
                voice.name,
                voice.path.display()
            );
        }
        return Ok(());
    }

    // Measures the warm path on this machine, in this build, out loud.
    if std::env::args().skip(1).any(|arg| arg == "--voice-test") {
        apply_saved_voice(&store::Settings::load());
        println!("{}", tts::self_test());
        return Ok(());
    }

    // Start a program by name and print the result, for a quick check outside
    // the window: JARVIS.exe --launch chrome
    if let Some(at) = std::env::args().position(|arg| arg == "--launch") {
        let name = std::env::args().nth(at + 1).unwrap_or_default();
        match shell::launch_app(&name) {
            Ok(message) => println!("{message}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }

    // One short check of brain, voice, mic and hearing, saved and printed.
    if std::env::args().skip(1).any(|arg| arg == "--self-test") {
        let settings = store::Settings::load();
        apply_saved_voice(&settings);
        let brain = loaded_brain(&settings);
        let mic = audio::Mic::open().map(|_| ());
        let report = selftest::run(
            selftest::BrainCheck {
                url: &brain.url,
                model: &brain.model,
                key: brain.key.as_deref(),
            },
            mic,
        );
        println!("{report}");
        return Ok(());
    }

    let settings = store::Settings::load();
    let icon = egui::IconData {
        rgba: include_bytes!("../icons/jarvis-64.rgba").to_vec(),
        width: 64,
        height: 64,
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("JARVIS — Local Console")
        .with_icon(std::sync::Arc::new(icon))
        .with_inner_size([1280.0, 860.0])
        .with_min_inner_size([900.0, 620.0]);
    if let Some(rect) = settings.window {
        let (x, y, w, h) = clamp_window(rect);
        viewport = viewport.with_position([x, y]).with_inner_size([w, h]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "JARVIS",
        options,
        Box::new(move |cc| Ok(Box::new(Jarvis::new(cc, settings)))),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        history_messages, short_speech, speakable, trim_chars, wake_command, wrap_lines,
        HISTORY_CHARS, RECALL_LINES, TURN_CHARS,
    };
    use crate::store::Turn;

    fn turn(from_user: bool, text: String) -> Turn {
        Turn {
            from_user,
            text,
            error: false,
        }
    }

    #[test]
    fn short_speech_says_the_first_few_lines_and_skips_code() {
        // The split needs two words per sentence, so a line holds two.
        let long = "One. Two. Three. Four. Five. Six. Seven.";
        assert_eq!(short_speech(long, false), "One. Two. Three. Four. Five. Six.");
        assert_eq!(short_speech(long, true), long);
        assert!(!speakable("open C:\\Users\\me"));
        assert!(speakable("Chrome is open."));
        let mixed = "Done. Path is C:\\temp\\out.txt. All good.";
        assert_eq!(short_speech(mixed, false), "All good.");
    }

    #[test]
    fn trims_long_text_and_marks_the_cut() {
        assert_eq!(trim_chars("short", 10), "short");
        let cut = trim_chars(&"a".repeat(TURN_CHARS + 50), TURN_CHARS);
        assert_eq!(cut.chars().count(), TURN_CHARS + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn finds_the_wake_phrase_as_a_whole_word() {
        assert_eq!(
            wake_command("Jarvis, open Chrome", "jarvis"),
            Some("open chrome".to_string())
        );
        assert_eq!(wake_command("jarvis", "jarvis"), Some(String::new()));
        assert_eq!(wake_command("Hey Jarvis", "jarvis"), Some(String::new()));
        assert_eq!(wake_command("jarvisos is a thing", "jarvis"), None);
        assert_eq!(wake_command("nothing here", "jarvis"), None);
        assert_eq!(wake_command("jarvis", ""), None);
    }

    #[test]
    fn history_keeps_the_newest_turns_and_notes_the_rest() {
        // Five full turns of 2000 characters: 6000 fit, the other two don't.
        let turns: Vec<Turn> = (1..=7)
            .map(|n| turn(true, format!("{n}").repeat(2000)))
            .collect();
        let refs: Vec<&Turn> = turns.iter().collect();
        let messages = history_messages(&refs);

        // One note, then the three newest turns, oldest first.
        assert_eq!(messages.len(), 1 + 3);
        let note = messages[0]["content"].as_str().unwrap_or_default();
        assert!(note.starts_with("Earlier in this conversation"));
        assert!(!note.contains("5555"), "kept turns are not repeated in the note");
        assert_eq!(messages[3]["content"].as_str().unwrap(), "7".repeat(2000));

        let kept: usize = messages[1..]
            .iter()
            .map(|m| m["content"].as_str().unwrap_or_default().chars().count())
            .sum();
        assert!(kept <= HISTORY_CHARS);
    }

    #[test]
    fn wraps_a_long_panel_line_at_word_gaps() {
        let text = wrap_lines("no device. Plug in a microphone, then click Retry mic.", 20);
        assert_eq!(text, "no device. Plug in a\nmicrophone, then\nclick Retry mic.");
        // Existing line breaks stay, and a giant word is cut to the width.
        let text = wrap_lines("short\nabcdefghijkl", 8);
        assert_eq!(text, "short\nabcdefgh\nijkl");
        assert!(text.lines().all(|line| line.chars().count() <= 8));
    }

    #[test]
    fn history_names_at_most_a_few_dropped_questions() {
        let turns: Vec<Turn> = (1..=20)
            .map(|n| turn(true, format!("question {n}").repeat(500)))
            .collect();
        let refs: Vec<&Turn> = turns.iter().collect();
        let messages = history_messages(&refs);
        let note = messages[0]["content"].as_str().unwrap_or_default();
        assert_eq!(note.matches(" · ").count(), RECALL_LINES - 1);
    }
}
