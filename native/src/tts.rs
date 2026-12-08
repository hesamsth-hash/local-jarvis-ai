// Speech out — Piper first, the Windows voice behind it.
//
// Piper is a small local neural voice: one exe and one .onnx model, run as a
// child process. It writes a wav, which SoundPlayer plays. When Piper isn't
// installed the Windows synthesiser speaks instead via System.Speech, so voice
// out works on a clean machine with nothing downloaded.
//
//   Piper:    JARVIS_PIPER         piper.exe, or the folder holding it
//             JARVIS_PIPER_VOICE   the .onnx model (its .onnx.json sits beside it)
//             JARVIS_PIPER_LENGTH_SCALE   1.0 normal, <1 faster (clamped 0.5–2.0)
//   Defaults: %USERPROFILE%\.jarvis\piper\piper.exe
//             %USERPROFILE%\.jarvis\models\en_US-ljspeech-medium.onnx
//
// Install all of it with one command:
//   powershell -ExecutionPolicy Bypass -File native\setup-voice.ps1
//
// Piper and SAPI both run as child processes, so the UI thread never blocks:
// lines are queued to one worker thread that speaks them in order.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::{Duration, Instant};

// Measured on this machine: about 5 s for a three-second sentence, roughly half
// of it loading the voice. A long reply takes proportionally longer, so the
// deadline is minutes rather than seconds — but a real hang is still killed.
const PIPER_TIMEOUT: Duration = Duration::from_secs(180);

enum Engine {
    Piper {
        exe: PathBuf,
        voice: PathBuf,
        length_scale: f32,
    },
    Sapi,
}

impl Engine {
    fn label(&self) -> String {
        match self {
            Engine::Piper { voice, .. } => {
                let name = voice
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("voice");
                format!("piper · {name}")
            }
            Engine::Sapi => "sapi · system voice".to_string(),
        }
    }
}

pub struct Speaker {
    jobs: Option<Sender<String>>,
    label: String,
}

impl Speaker {
    pub fn new() -> Self {
        let Some(engine) = detect() else {
            return Self {
                jobs: None,
                label: "none".to_string(),
            };
        };

        let label = engine.label();
        let (jobs, job_rx) = channel::<String>();
        thread::spawn(move || {
            while let Ok(text) = job_rx.recv() {
                speak(&engine, &text);
            }
        });

        Self {
            jobs: Some(jobs),
            label,
        }
    }

    pub fn available(&self) -> bool {
        self.jobs.is_some()
    }

    /// What the readout shows, e.g. "piper · en_US-ljspeech-medium".
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Queue a line. Returns false when speech is unavailable on this platform.
    pub fn say(&self, text: &str) -> bool {
        let clean = text.trim();
        if clean.is_empty() {
            return false;
        }
        match &self.jobs {
            Some(jobs) => jobs.send(clean.to_string()).is_ok(),
            None => false,
        }
    }
}

fn detect() -> Option<Engine> {
    if cfg!(not(windows)) {
        return None;
    }
    Some(piper()?.unwrap_or(Engine::Sapi))
}

/// The configured Piper, if both the exe and the model are really there.
fn piper() -> Option<Option<Engine>> {
    let exe = piper_exe()?;
    let voice = piper_voice()?;
    Some(Some(Engine::Piper {
        exe,
        voice,
        length_scale: length_scale(),
    }))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn piper_exe() -> Option<PathBuf> {
    let candidates = match std::env::var_os("JARVIS_PIPER").map(PathBuf::from) {
        Some(path) if path.is_file() => vec![path],
        Some(dir) => vec![
            dir.join("piper.exe"),
            dir.join("piper").join("piper.exe"),
            dir.join("piper_windows_amd64").join("piper.exe"),
        ],
        None => home()
            .map(|home| {
                // The 2023.11 windows zip unpacks to piper\piper.exe; the setup
                // script flattens it to .jarvis\piper\piper.exe.
                let base = home.join(".jarvis").join("piper");
                vec![
                    base.join("piper.exe"),
                    base.join("piper").join("piper.exe"),
                    base.join("piper_windows_amd64").join("piper.exe"),
                ]
            })
            .unwrap_or_default(),
    };
    candidates.into_iter().find(|path| path.is_file())
}

fn piper_voice() -> Option<PathBuf> {
    let candidates = match std::env::var_os("JARVIS_PIPER_VOICE").map(PathBuf::from) {
        Some(path) => vec![path],
        None => home()
            .map(|home| {
                let base = home.join(".jarvis");
                vec![
                    base.join("models").join("en_US-ljspeech-medium.onnx"),
                    base.join("voices").join("en_US-ljspeech-medium.onnx"),
                    base.join("piper").join("en_US-ljspeech-medium.onnx"),
                ]
            })
            .unwrap_or_default(),
    };
    // Piper needs the config beside the model; half a voice doesn't work.
    candidates
        .into_iter()
        .find(|path| path.is_file() && with_json(path).is_file())
}

fn with_json(model: &Path) -> PathBuf {
    let mut name = model.as_os_str().to_os_string();
    name.push(".json");
    PathBuf::from(name)
}

/// `--voice-check`: the text the SPEAK row shows, and the paths behind it,
/// printed instead of opening the window.
pub fn report() -> String {
    let engine = detect();
    let mut out = format!(
        "SPEAK        {}",
        engine
            .as_ref()
            .map(|engine| engine.label())
            .unwrap_or_else(|| "none".to_string())
    );

    if cfg!(not(windows)) {
        out.push_str("\n             speech out is Windows-only");
        return out;
    }

    match piper_exe() {
        Some(path) => out.push_str(&format!("\npiper        {}", path.display())),
        None => out.push_str(
            "\npiper        not found (default: %USERPROFILE%\\.jarvis\\piper\\piper.exe)",
        ),
    }
    match piper_voice() {
        Some(path) => {
            out.push_str(&format!("\nvoice        {}", path.display()));
            out.push_str(&format!("\nconfig       {}", with_json(&path).display()));
        }
        None => out.push_str(
            "\nvoice        not found (default: %USERPROFILE%\\.jarvis\\models\\\
             en_US-ljspeech-medium.onnx)",
        ),
    }
    out.push_str(&format!("\nlength_scale {:.2}", length_scale()));
    out
}

fn length_scale() -> f32 {
    std::env::var("JARVIS_PIPER_LENGTH_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<f32>().ok())
        .map(|value| value.clamp(0.5, 2.0))
        .unwrap_or(1.0)
}

fn speak(engine: &Engine, text: &str) {
    // Spoken lines are prose, not markup: drop markdown noise and newlines.
    let line = text
        .replace(['*', '`', '#'], "")
        .replace(['\n', '\r'], " ");
    let line = line.trim();
    if line.is_empty() {
        return;
    }

    match engine {
        Engine::Piper {
            exe,
            voice,
            length_scale,
        } => {
            if !speak_piper(exe, voice, *length_scale, line) {
                speak_sapi(line);
            }
        }
        Engine::Sapi => speak_sapi(line),
    }
}

/// Returns true only when Piper produced a wav and it was played.
fn speak_piper(exe: &Path, voice: &Path, length_scale: f32, text: &str) -> bool {
    let wav = std::env::temp_dir().join(format!("jarvis-speech-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&wav);

    let mut command = Command::new(exe);
    command
        .arg("-m")
        .arg(voice)
        .arg("-f")
        .arg(&wav)
        .arg("--length_scale")
        .arg(format!("{length_scale:.2}"))
        .arg("--sentence_silence")
        .arg("0.15")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    quiet(&mut command);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            eprintln!("speech: couldn't start Piper ({error})");
            return false;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
        let _ = stdin.write_all(b"\n");
    }

    // Drain stderr on its own thread so a chatty Piper can't fill the pipe
    // and wedge the wait below.
    let noise = child.stderr.take().map(|mut stream| {
        thread::spawn(move || {
            let mut text = String::new();
            let _ = stream.read_to_string(&mut text);
            text
        })
    });

    let ok = finish(&mut child);
    if let Some(handle) = noise {
        if let Ok(text) = handle.join() {
            let text = text.trim();
            if !text.is_empty() {
                eprintln!("speech: piper: {text}");
            }
        }
    }
    if !ok {
        return false;
    }
    if !wav.is_file() {
        eprintln!("speech: Piper produced no audio");
        return false;
    }

    let played = play(&wav);
    let _ = std::fs::remove_file(&wav);
    played
}

/// Wait for the child, but never forever: kill it at the deadline.
fn finish(child: &mut Child) -> bool {
    let deadline = Instant::now() + PIPER_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    eprintln!("speech: Piper took too long");
                    return false;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                eprintln!("speech: {error}");
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn play(wav: &Path) -> bool {
    let path = wav.display().to_string().replace('\'', "''");
    let script = format!("$p = New-Object System.Media.SoundPlayer '{path}'; $p.PlaySync()");
    powershell(&script)
}

fn speak_sapi(text: &str) {
    let escaped = text.replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.Rate = 1; $s.Volume = 100; $s.Speak('{escaped}')"
    );
    powershell(&script);
}

/// Run a script through PowerShell. -EncodedCommand (UTF-16LE base64) means
/// quotes and apostrophes in the text can never break out of the command line.
fn powershell(script: &str) -> bool {
    let encoded = base64_utf16(script);
    let mut command = Command::new("powershell");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            encoded.as_str(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    quiet(&mut command);

    match command.output() {
        Ok(output) => {
            let noise = String::from_utf8_lossy(&output.stderr);
            let noise = noise.trim();
            if !noise.is_empty() {
                eprintln!("speech: {noise}");
            }
            output.status.success()
        }
        Err(error) => {
            eprintln!("speech: couldn't start PowerShell: {error}");
            false
        }
    }
}

fn quiet(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// PowerShell's -EncodedCommand wants base64 of UTF-16LE.
fn base64_utf16(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    base64(&bytes)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b1 = chunk[0] as u32;
        let b2 = *chunk.get(1).unwrap_or(&0) as u32;
        let b3 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b1 << 16) | (b2 << 8) | b3;
        out.push(ALPHABET[(triple >> 18) as usize & 63] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(triple >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[triple as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
