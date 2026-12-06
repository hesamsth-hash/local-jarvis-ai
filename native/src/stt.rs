// Speech to text — Whisper, on a worker thread.
//
// The model is loaded lazily on the first utterance and then kept, because
// reading a 140 MB ggml file costs about a second. The thread owns the context
// and answers one utterance at a time; the UI only sends samples and polls.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub struct Transcriber {
    jobs: Sender<Vec<f32>>,
    done: Receiver<Result<String, String>>,
    model: PathBuf,
    /// `None` lets Whisper detect the language (needs a multilingual model).
    language: Option<String>,
}

impl Transcriber {
    pub fn new() -> Self {
        let model = model_path();
        let language = language_setting();
        let (jobs, job_rx) = channel::<Vec<f32>>();
        let (done_tx, done) = channel();

        let path = model.clone();
        let speak = language.clone();
        thread::spawn(move || {
            let mut context: Option<WhisperContext> = None;
            while let Ok(samples) = job_rx.recv() {
                let result = match ensure(&mut context, &path) {
                    Ok(ctx) => run(ctx, &samples, speak.as_deref()),
                    Err(error) => Err(error),
                };
                if done_tx.send(result).is_err() {
                    return; // window closed
                }
            }
        });

        Self {
            jobs,
            done,
            model,
            language,
        }
    }

    /// "auto" (or a multilingual model) when nothing is forced.
    pub fn language(&self) -> &str {
        self.language.as_deref().unwrap_or("auto")
    }

    pub fn model(&self) -> &PathBuf {
        &self.model
    }

    pub fn model_installed(&self) -> bool {
        self.model.is_file()
    }

    /// Hand an utterance to the worker. Returns false if it has stopped.
    pub fn submit(&self, samples: Vec<f32>) -> bool {
        self.jobs.send(samples).is_ok()
    }

    pub fn poll(&self) -> Option<Result<String, String>> {
        self.done.try_recv().ok()
    }
}

/// Where the ggml model lives: `JARVIS_WHISPER_MODEL`, else
/// `%USERPROFILE%\.jarvis\models\ggml-base.en.bin`.
pub fn model_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("JARVIS_WHISPER_MODEL") {
        if !explicit.is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    PathBuf::from(home)
        .join(".jarvis")
        .join("models")
        .join("ggml-base.en.bin")
}

/// `JARVIS_WHISPER_LANG`: "en" by default. Set "auto" for detection, which
/// only works with a multilingual model (ggml-base.bin, not base.en).
fn language_setting() -> Option<String> {
    let value = std::env::var("JARVIS_WHISPER_LANG").unwrap_or_else(|_| "en".to_string());
    let value = value.trim().to_lowercase();
    if value.is_empty() || value == "auto" {
        None
    } else {
        Some(value)
    }
}

fn ensure<'a>(
    slot: &'a mut Option<WhisperContext>,
    path: &PathBuf,
) -> Result<&'a mut WhisperContext, String> {
    if slot.is_none() {
        if !path.is_file() {
            return Err(format!(
                "No speech model at {} — download ggml-base.en.bin into that folder \
                 (or set JARVIS_WHISPER_MODEL).",
                path.display()
            ));
        }
        let context = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .map_err(|e| format!("Couldn't load the speech model: {e}"))?;
        *slot = Some(context);
    }
    Ok(slot.as_mut().expect("just set"))
}

fn run(
    context: &mut WhisperContext,
    samples: &[f32],
    language: Option<&str>,
) -> Result<String, String> {
    if samples.len() < crate::audio::MIN_SAMPLES {
        return Err("That was too short — hold Ctrl+Space while you speak.".to_string());
    }

    let mut state = context
        .create_state()
        .map_err(|e| format!("Couldn't start the speech model: {e}"))?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(language);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);

    state
        .full(params, samples)
        .map_err(|e| format!("Speech recognition failed: {e}"))?;

    let mut text = String::new();
    for index in 0..state.full_n_segments() {
        if let Some(segment) = state.get_segment(index) {
            let part = segment
                .to_str_lossy()
                .map(|c| c.into_owned())
                .unwrap_or_default();
            text.push_str(&part);
        }
    }

    let text = text.trim().to_string();
    if text.is_empty() {
        Err("I didn't catch any words in that.".to_string())
    } else {
        Ok(text)
    }
}
