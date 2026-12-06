// Speech out — the Windows voice, via SAPI.
//
// No audio crate and no model download: Windows already ships a synthesiser,
// and `System.Speech` reaches it from PowerShell. The script is passed as
// -EncodedCommand (UTF-16LE base64) so quotes and apostrophes in the reply can
// never break out of the command line. Speaking runs on its own thread, so the
// window keeps animating while it talks.
//
// This is the OS voice, not Kokoro. A neural voice is a model + runtime of its
// own; this keeps the first native voice working with nothing installed.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::thread;

pub struct Speaker {
    jobs: Option<Sender<String>>,
}

impl Speaker {
    pub fn new() -> Self {
        if cfg!(not(windows)) {
            return Self { jobs: None };
        }
        let (jobs, job_rx) = channel::<String>();
        thread::spawn(move || {
            while let Ok(text) = job_rx.recv() {
                speak(&text);
            }
        });
        Self { jobs: Some(jobs) }
    }

    pub fn available(&self) -> bool {
        self.jobs.is_some()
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

fn speak(text: &str) {
    // Spoken lines are prose, not markup: drop markdown noise and newlines.
    let flattened: String = text
        .replace(['*', '`', '#'], "")
        .replace(['\n', '\r'], " ");
    let escaped = flattened.replace('\'', "''");

    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.Rate = 1; $s.Volume = 100; $s.Speak('{escaped}')"
    );

    let encoded = base64_utf16(&script);
    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        encoded.as_str(),
    ]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    match command.spawn() {
        Ok(mut child) => {
            let mut noise = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut noise);
            }
            let _ = child.wait();
            if !noise.trim().is_empty() {
                eprintln!("speech: {}", noise.trim());
            }
        }
        Err(error) => eprintln!("speech: couldn't start PowerShell: {error}"),
    }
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
