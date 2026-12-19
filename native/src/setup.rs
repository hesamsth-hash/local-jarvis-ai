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

/// How many of the last log lines are shown in the panel when setup fails.
const LOG_TAIL_LINES: usize = 12;
/// The most characters of the log shown, so a long error cannot fill the panel.
const LOG_TAIL_CHARS: usize = 700;
const LOG_LINE_CHARS: usize = 140;

/// The last non-empty lines of a setup log, each cut if it is too long and the
/// whole cut if it is longer than the panel can show. The newest lines win.
fn tail(text: &str, lines: usize) -> String {
    let all: Vec<String> = text
        .lines()
        .map(|line| line.trim_end())
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            if line.chars().count() > LOG_LINE_CHARS {
                format!(
                    "{}…",
                    line.chars().take(LOG_LINE_CHARS - 1).collect::<String>()
                )
            } else {
                line.to_string()
            }
        })
        .collect();
    let skip = all.len().saturating_sub(lines);
    let mut out = all[skip..].join("\n");
    if out.chars().count() > LOG_TAIL_CHARS {
        let cut = out.chars().count() - LOG_TAIL_CHARS;
        out = format!("…{}", out.chars().skip(cut).collect::<String>());
    }
    out
}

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
            let code = output
                .status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "?".to_string());
            let _ = std::fs::write(&log, format!("{text}\nExit code: {code}\n"));
            if output.status.success() {
                Ok("Setup finished. Restart JARVIS to use the new voice and mic.".to_string())
            } else {
                let last = tail(&text, LOG_TAIL_LINES);
                if last.is_empty() {
                    Err(format!(
                        "Setup failed (exit code {code}). Open {} to see why.",
                        log.display()
                    ))
                } else {
                    Err(format!(
                        "Setup failed (exit code {code}). Last log lines:\n{last}"
                    ))
                }
            }
        })();
        let _ = tx.send(result);
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::tail;

    #[test]
    fn keeps_only_the_last_log_lines() {
        let log = "one\ntwo\n\nthree\nfour";
        assert_eq!(tail(log, 2), "three\nfour");
        assert_eq!(tail("", 5), "");
        assert_eq!(tail("  \n\n ", 5), "");
    }

    #[test]
    fn cuts_a_very_long_log_line() {
        let log = format!("start\n{}", "x".repeat(500));
        let out = tail(&log, 1);
        assert!(out.starts_with('x'));
        assert!(out.ends_with('…'));
        assert!(out.chars().count() <= 141);
    }
}
