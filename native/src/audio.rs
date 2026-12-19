// Microphone capture.
//
// cpal opens the default input device once and keeps the stream alive for the
// life of the app. While "recording" is set, the callback downmixes each frame
// to mono and appends it; nothing is buffered otherwise, so an idle JARVIS is
// not holding your audio. Whisper wants 16 kHz mono f32, so `finish` resamples
// whatever the device gave us (usually 44.1/48 kHz).

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};

pub const WHISPER_RATE: u32 = 16_000;
/// Below this there is nothing for the model to chew on.
pub const MIN_SAMPLES: usize = 6_400; // 0.4 s at 16 kHz

#[derive(Default)]
struct Shared {
    buf: Vec<f32>,
    level: f32,
    recording: bool,
    /// Rolling limit while the wake word watches; 0 keeps every sample.
    cap: usize,
}

pub struct Mic {
    /// Dropping the stream stops capture, so it is held for the app's lifetime.
    _stream: cpal::Stream,
    shared: Arc<Mutex<Shared>>,
    rate: u32,
}

impl Mic {
    pub fn open() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or_else(|| {
            "No microphone was found on this PC. Plug one in, then click Retry mic.".to_string()
        })?;
        let supported = device.default_input_config().map_err(|e| {
            format!(
                "The microphone has no usable input format: {e}. Check Windows Settings > System > Sound > Input, then click Retry mic."
            )
        })?;

        let format = supported.sample_format();
        let config: StreamConfig = supported.config();
        let rate = config.sample_rate.0;
        let channels = config.channels;
        let shared = Arc::new(Mutex::new(Shared::default()));

        let stream = match format {
            SampleFormat::F32 => {
                let sh = shared.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[f32], _: &cpal::InputCallbackInfo| {
                        feed(&sh, data.iter().copied(), channels)
                    },
                    on_device_error,
                    None,
                )
            }
            SampleFormat::I16 => {
                let sh = shared.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[i16], _: &cpal::InputCallbackInfo| {
                        feed(&sh, data.iter().map(|s| *s as f32 / 32_768.0), channels)
                    },
                    on_device_error,
                    None,
                )
            }
            SampleFormat::U16 => {
                let sh = shared.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[u16], _: &cpal::InputCallbackInfo| {
                        feed(
                            &sh,
                            data.iter().map(|s| (*s as f32 - 32_768.0) / 32_768.0),
                            channels,
                        )
                    },
                    on_device_error,
                    None,
                )
            }
            other => {
                return Err(format!(
                    "Unsupported microphone format ({other:?}). Set another microphone as the default input, then click Retry mic."
                ))
            }
        }
        .map_err(|e| {
            format!(
                "Couldn't open the microphone: {e}. Check Windows Settings > Privacy & security > Microphone, then click Retry mic."
            )
        })?;

        stream
            .play()
            .map_err(|e| format!("Couldn't start the microphone: {e}. Check the microphone in Windows Sound settings, then click Retry mic."))?;

        Ok(Self {
            _stream: stream,
            shared,
            rate,
        })
    }

    pub fn begin(&self) {
        let mut shared = lock(&self.shared);
        shared.buf.clear();
        shared.level = 0.0;
        shared.cap = 0;
        shared.recording = true;
    }

    /// Watch for the wake word: keep listening, but hold only the newest
    /// `seconds` of sound, so an idle session does not grow a buffer.
    pub fn begin_wake(&self, seconds: f32) {
        let mut shared = lock(&self.shared);
        if shared.recording {
            return; // push-to-talk already owns the microphone
        }
        shared.buf.clear();
        shared.level = 0.0;
        shared.cap = (self.rate as f32 * seconds.max(0.1)) as usize;
        shared.recording = true;
    }

    /// Stop recording and hand back mono 16 kHz samples.
    pub fn finish(&self) -> Vec<f32> {
        let taken = {
            let mut shared = lock(&self.shared);
            shared.recording = false;
            shared.level = 0.0;
            shared.cap = 0;
            std::mem::take(&mut shared.buf)
        };
        resample(&taken, self.rate)
    }

    /// 0..1 input level, for the orb and the meter.
    pub fn level(&self) -> f32 {
        lock(&self.shared).level
    }
}

/// A short reason and a fix hint for a microphone that failed to open, so the
/// panel can say no device or blocked by Windows instead of only "unavailable".
pub fn describe_error(raw: &str) -> (String, String) {
    let lower = raw.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(*needle));
    if has(&["no microphone"]) {
        (
            "no device".to_string(),
            "Plug in a microphone, then click Retry mic.".to_string(),
        )
    } else if has(&[
        "access is denied",
        "0x80070005",
        "permission",
        "denied",
        "not allowed",
        "privacy",
        "unauthorized",
    ]) {
        (
            "blocked by Windows".to_string(),
            "Open Windows Settings > Privacy & security > Microphone, allow desktop apps to use it, then click Retry mic.".to_string(),
        )
    } else if has(&[
        "no longer available",
        "not found",
        "unplugged",
        "removed",
        "disconnected",
    ]) {
        (
            "device missing".to_string(),
            "Reconnect the microphone, then click Retry mic.".to_string(),
        )
    } else if has(&["busy", "in use", "exclusive"]) {
        (
            "device busy".to_string(),
            "Close the app that is using the microphone, then click Retry mic.".to_string(),
        )
    } else if has(&["format", "samples"]) {
        (
            "unsupported format".to_string(),
            "Set another microphone as the default input in Windows Sound settings, then click Retry mic.".to_string(),
        )
    } else {
        (
            "cannot open".to_string(),
            "Check the microphone in Windows Settings > System > Sound > Input, then click Retry mic.".to_string(),
        )
    }
}

fn lock(shared: &Arc<Mutex<Shared>>) -> std::sync::MutexGuard<'_, Shared> {
    // A panic in the audio callback must not poison the app.
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn on_device_error(error: cpal::StreamError) {
    eprintln!("microphone stream error: {error}");
}

/// Downmix interleaved frames to mono and track the level. Runs on the audio
/// thread, so it does only cheap work.
fn feed(shared: &Arc<Mutex<Shared>>, samples: impl Iterator<Item = f32>, channels: u16) {
    let mut shared = lock(shared);
    if !shared.recording {
        return;
    }
    let channels = channels.max(1) as usize;
    let mut sum = 0.0;
    let mut seen = 0usize;
    let mut peak: f32 = 0.0;

    for sample in samples {
        sum += sample;
        seen += 1;
        if seen == channels {
            let mono = (sum / channels as f32).clamp(-1.0, 1.0);
            shared.buf.push(mono);
            peak = peak.max(mono.abs());
            sum = 0.0;
            seen = 0;
        }
    }

    // A rolling window drops its oldest sound once it is a little over the cap.
    if shared.cap > 0 && shared.buf.len() > shared.cap + shared.cap / 10 {
        let excess = shared.buf.len() - shared.cap;
        shared.buf.drain(..excess);
    }

    // Speech peaks around 0.05–0.2, so scale up and ease so the meter is readable.
    let target = (peak * 4.0).min(1.0);
    shared.level = shared.level * 0.6 + target * 0.4;
}

/// Linear resample to 16 kHz mono. Good enough for speech recognition.
fn resample(samples: &[f32], from: u32) -> Vec<f32> {
    if from == WHISPER_RATE || samples.is_empty() {
        return samples.to_vec();
    }
    let step = from as f64 / WHISPER_RATE as f64;
    let out_len = (samples.len() as f64 / step) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * step;
        let idx = pos as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples.get(idx).copied().unwrap_or(0.0);
        let b = samples.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::describe_error;

    #[test]
    fn names_the_mic_problem_and_the_fix() {
        let (short, hint) = describe_error("No microphone was found on this PC.");
        assert_eq!(short, "no device");
        assert!(hint.contains("Plug in a microphone"));

        let (short, hint) =
            describe_error("Couldn't open the microphone: Access is denied. (0x80070005)");
        assert_eq!(short, "blocked by Windows");
        assert!(hint.contains("Privacy & security > Microphone"));

        let (short, _) = describe_error("something else went wrong");
        assert_eq!(short, "cannot open");
    }
}
