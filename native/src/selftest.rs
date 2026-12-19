// One short self-test of the parts JARVIS needs: brain, voice, mic, hearing.
//
// It runs on a worker thread at start, on the "Run self-test" button, and from
// `jarvis-native --self-test`, which prints the report and exits. The report is
// also written to %USERPROFILE%\.jarvis\self-test.txt, so the state of an
// install can be checked without clicking anything.

use std::path::PathBuf;

/// The brain to test: the address, model and key the console would use now.
pub struct BrainCheck<'a> {
    pub url: &'a str,
    pub model: &'a str,
    pub key: Option<&'a str>,
}

/// Where the report is saved.
pub fn report_path() -> PathBuf {
    crate::store::folder().join("self-test.txt")
}

/// Run every check and return the report. The report is also saved to
/// self-test.txt (best effort: a failed write does not lose the report).
pub fn run(brain: BrainCheck<'_>, mic: Result<(), String>) -> String {
    // Brain: a local address needs no key. For a cloud brain without a key the
    // answer is already known, so no request is sent.
    let local = brain.url.contains("127.0.0.1") || brain.url.contains("localhost");
    let brain_row = if !local && brain.key.is_none() {
        (
            false,
            "No key set for this brain. Paste one in the BRAIN panel, then click Save brain."
                .to_string(),
        )
    } else {
        match crate::brain::ping(brain.url, brain.model, brain.key) {
            Ok(answer) => (true, format!("{} · {answer}", brain.model)),
            Err(error) => (false, error),
        }
    };

    let (voice_ok, voice_text) = crate::tts::piper_status();

    let mic_row = match mic {
        Ok(()) => (true, "Microphone ready".to_string()),
        Err(error) => {
            let (short, hint) = crate::audio::describe_error(&error);
            (false, format!("{short}. {hint}"))
        }
    };

    let model = crate::stt::model_path();
    let model_name = model
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("model")
        .to_string();
    let hear_row = if model.is_file() {
        (true, format!("Whisper ready · {model_name}"))
    } else {
        (
            false,
            format!("Whisper model missing at {}", model.display()),
        )
    };

    let rows = [
        ("BRAIN", brain_row.0, brain_row.1),
        ("VOICE", voice_ok, voice_text),
        ("MIC", mic_row.0, mic_row.1),
        ("HEAR", hear_row.0, hear_row.1),
    ];

    let ready = rows.iter().filter(|row| row.1).count();
    let total = rows.len();
    let mut out = String::from("JARVIS self-test\n");
    for (name, ok, text) in rows {
        let status = if ok { "OK" } else { "MISSING" };
        out.push_str(&format!("{name:<7} {status:<7} {text}\n"));
    }
    out.push_str(&format!("\n{ready} of {total} checks are ready.\n"));

    let _ = std::fs::write(report_path(), &out);
    out
}
