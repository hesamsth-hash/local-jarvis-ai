// The shell half of the old desktop bridge: run a command, open a thing.
//
// In the Tauri build these were run_capture and open_url -- commands the
// browser frontend invoked over IPC. There is no IPC here and no browser, so
// they are plain functions the console calls; the parts that mattered (a
// deadline, a drained pipe, killing the whole process tree) came across.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// What a command left behind.
pub struct Output {
    pub ok: bool,
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// The part a person wants to read: output if there is any, the error if
    /// there isn't, and always the exit code -- bounded so a runaway listing
    /// can't fill the transcript.
    pub fn summary(&self) -> String {
        let stdout = self.stdout.trim();
        let stderr = self.stderr.trim();
        let text = if !stdout.is_empty() { stdout } else { stderr };
        let text: String = text.chars().take(2000).collect();
        let state = if self.ok { "ok" } else { "failed" };
        if text.is_empty() {
            format!("exit {} - {state} - no output", self.code)
        } else {
            format!("exit {} - {state}\n{text}", self.code)
        }
    }
}

/// Run a script line through the platform shell and read the result back.
///
/// The timeout is not advisory: past it the whole process tree is killed,
/// because Child::kill alone would only reap cmd.exe and leave whatever it
/// started running.
pub fn run(script: &str, timeout: Duration) -> Output {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("cmd");
        command.args(["/C", script]);
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    };

    let mut child = match command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return Output {
                ok: false,
                code: -1,
                stdout: String::new(),
                stderr: format!("couldn't start the shell ({error})"),
            }
        }
    };

    // Both pipes are drained on their own threads: a chatty command would
    // otherwise fill a pipe buffer and deadlock the wait below.
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let out_reader = std::thread::spawn(move || drain(out_pipe));
    let err_reader = std::thread::spawn(move || drain(err_pipe));

    let deadline = Instant::now() + timeout;
    let mut status = None;
    loop {
        match child.try_wait() {
            Ok(Some(code)) => {
                status = Some(code);
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_tree(&mut child);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                kill_tree(&mut child);
                return Output {
                    ok: false,
                    code: -1,
                    stdout: drain_join(out_reader),
                    stderr: format!("waiting failed ({error})"),
                };
            }
        }
    }

    let stdout = drain_join(out_reader);
    let stderr = drain_join(err_reader);
    match status {
        Some(status) => Output {
            ok: status.success(),
            code: status.code().unwrap_or(-1),
            stdout,
            stderr,
        },
        None => Output {
            ok: false,
            code: -1,
            stdout,
            stderr: format!(
                "{stderr}\ntimed out after {} s",
                timeout.as_secs_f32().round()
            )
            .trim()
            .to_string(),
        },
    }
}

/// Open a URL, a document, a folder or an app by name, through the shell's own
/// handler -- the same thing the Tauri open_url did.
pub fn open(target: &str) -> Result<String, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("Nothing to open -- try /open https://example.com".to_string());
    }

    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("cmd");
        // `start` reads the first quoted argument as a window title, so an
        // empty title has to come first or a URL ending in a quote is eaten.
        command.args(["/C", "start", "", target]);
        command.creation_flags(0x0800_0000);
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(target);
        command
    };

    match command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(mut child) => {
            let _ = child.wait();
            Ok(format!("Opened {target}."))
        }
        Err(error) => Err(format!("Couldn't open {target} ({error})")),
    }
}

fn drain(pipe: Option<impl Read>) -> String {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).to_string()
}

fn drain_join(handle: std::thread::JoinHandle<String>) -> String {
    handle.join().unwrap_or_default()
}

/// Show a system tray balloon notification. Uses only what ships with Windows,
/// so there is no extra crate to fetch and no toast dependency to install.
pub fn notify(title: &str, body: &str) -> Result<String, String> {
    let title = title.trim();
    let body = body.trim();
    if title.is_empty() {
        return Err("Usage: /notify <title> | <body>".to_string());
    }
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; \
         $n = New-Object System.Windows.Forms.NotifyIcon; \
         $n.Icon = [System.Drawing.SystemIcons]::Information; \
         $n.Visible = $true; \
         $n.ShowBalloonTip(4000, '{title}', '{body}', [System.Windows.Forms.ToolTipIcon]::Info); \
         Start-Sleep -Seconds 4; \
         $n.Dispose();",
        title = ps_quote(title),
        body = ps_quote(body),
    );
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    match command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(mut child) => {
            let _ = child.wait();
            Ok(format!("Notified: {title}"))
        }
        Err(error) => Err(format!("Couldn't notify ({error})")),
    }
}

/// Quote a string for a single-quoted PowerShell literal.
fn ps_quote(value: &str) -> String {
    value.replace('\'', "''")
}

fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}
