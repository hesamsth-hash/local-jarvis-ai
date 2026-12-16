// One-click speech setup.
//
// Runs the same setup-voice.ps1 the repo ships, so the console can fetch Piper
// and Whisper without a terminal. The script is baked into the exe, because an
// installed JARVIS does not sit next to the source tree. Output goes to
// %USERPROFILE%\.jarvis\setup-voice.log, and the worker sends the result back
// to the panel.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use eframe::egui;

/// The setup script, as text.
const SCRIPT: &str = include_str!("../setup-voice.ps1");

fn folder() -> PathBuf {
    crate::store::folder()
}

/// Start the setup on a worker thread. `need_whisper` and `need_piper` pick
/// the parts to download; anything already in place is skipped by the script.
pub fn run(
    need_whisper: bool,
    need_piper: bool,
    tx: Sender<Result<String, String>>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let dir = folder();
        let _ = std::fs::create_dir_all(&dir);
        let script = dir.join("setup-voice.ps1");
        let log = dir.join("setup-voice.log");
        let result = (|| -> Result<String, String> {
            std::fs::write(&script, SCRIPT)
                .map_err(|e| format!("Couldn't write the setup script: {e}"))?;
            let mut command = Command::new("powershell.exe");
            command
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script);
            if !need_whisper {
                command.arg("-SkipWhisper");
            }
            if !need_piper {
                command.arg("-SkipPiper");
            }
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000);
            }
            let child = command
                .spawn()
                .map_err(|e| format!("Couldn't start PowerShell: {e}"))?;
            let output = child
                .wait_with_output()
                .map_err(|e| format!("Setup stopped: {e}"))?;
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let _ = std::fs::write(&log, &text);
            if output.status.success() {
                Ok("Setup finished. Restart JARVIS to use the new voice and mic.".to_string())
            } else {
                Err(format!(
                    "Setup failed. Open {} to see why.",
                    log.display()
                ))
            }
        })();
        let _ = tx.send(result);
        ctx.request_repaint();
    });
}
