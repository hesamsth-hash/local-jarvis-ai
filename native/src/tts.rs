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
//             %USERPROFILE%\.jarvis\models\en_US-lessac-medium.onnx  (male)
//             %USERPROFILE%\.jarvis\models\en_US-ljspeech-medium.onnx  (older)
//             length_scale 0.85 — a little faster than normal, the way JARVIS talks
//
// The speed can be changed while the console runs, with `/speed 0.8` for
// example. The warm Piper is restarted so the new speed takes effect at once.
//
// Install all of it with one command:
//   powershell -ExecutionPolicy Bypass -File native\setup-voice.ps1
//
// Piper and SAPI both run as child processes, so the UI thread never blocks:
// lines are queued to one worker thread that speaks them in order.
//
// Piper runs warm. Loading the 63 MB voice costs about 2.7 s, which would be
// paid on every single answer, so one process is started at the first reply and
// fed a JSON line per reply through --json-input. That leaves roughly 0.4–1.9 s
// of actual synthesis. If the warm process dies or stops answering, the line is
// synthesized one-shot, and SAPI still speaks when neither works.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

// Measured on this machine: about 5.7 s for a three-second sentence when the
// process is cold, roughly half of it loading the voice; 0.4–1.9 s warm. A long
// reply takes proportionally longer, so the deadline is minutes rather than
// seconds — but a real hang still gets killed.
const PIPER_TIMEOUT: Duration = Duration::from_secs(180);

/// How long Piper takes over each phoneme: 1.0 is its own pace, less is faster.
const DEFAULT_SPEED: f32 = 0.85;

enum Engine {
    Piper { exe: PathBuf, voice: PathBuf },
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
    /// Each line carries the stop counter it was queued at, so a line that was
    /// stopped while it waited is dropped instead of spoken late.
    jobs: Option<Sender<(String, u64)>>,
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
        let (jobs, job_rx) = channel::<(String, u64)>();
        thread::spawn(move || {
            // Load the voice now, while the console is still drawing, so even the
            // first answer skips the seconds the load costs.
            let mut warm = match &engine {
                Engine::Piper { exe, voice } => Warm::start(exe, voice, speed()),
                Engine::Sapi => None,
            };
            while let Ok((text, queued_at)) = job_rx.recv() {
                // A stop that landed while this line waited drops it unspoken.
                if cancelled(queued_at) {
                    eprintln!("speech: dropped a line that was stopped while it waited");
                    continue;
                }
                speak(&engine, &text, queued_at, &mut warm);
            }
            // Dropping the last warm process kills it: see `impl Drop for Warm`.
            drop(warm);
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

    /// Stop the answer that is being spoken now, and skip what follows it.
    /// Queued lines from before the stop are dropped. The next `say` speaks.
    pub fn stop(&self) {
        // Bump first: a line that is still synthesising must not start playing.
        CANCEL.fetch_add(1, Ordering::SeqCst);
        let pid = playing_slot().lock().ok().and_then(|mut slot| slot.take());
        if let Some(pid) = pid {
            kill(pid);
        }
    }

    /// Queue a line. Returns false when speech is unavailable on this platform.
    pub fn say(&self, text: &str) -> bool {
        let clean = text.trim();
        if clean.is_empty() {
            return false;
        }
        match &self.jobs {
            Some(jobs) => enqueue(jobs, clean),
            None => false,
        }
    }
}

/// Queue one line, tagged with the stop counter of this moment.
fn enqueue(jobs: &Sender<(String, u64)>, text: &str) -> bool {
    jobs.send((text.to_string(), generation())).is_ok()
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
    Some(Some(Engine::Piper { exe, voice }))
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
                // A male voice first, then the older female one, so installs
                // that only have ljspeech keep speaking. Ryan is not used: its
                // sounds need a newer Piper than the one this app ships with.
                let names = ["en_US-lessac-medium.onnx", "en_US-ljspeech-medium.onnx"];
                let folders = ["models", "voices", "piper"];
                let mut paths = Vec::new();
                for name in names {
                    for folder in folders {
                        paths.push(base.join(folder).join(name));
                    }
                }
                paths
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
    out.push_str(&format!("\nlength_scale {:.2}", speed()));
    out
}

/// `--voice-test`: speak two short lines through the same worker the window
/// uses, timing each, so the warm path can be measured without a window, a mic
/// or a model behind it.
pub fn self_test() -> String {
    let Some(engine) = detect() else {
        return "SPEAK        none".to_string();
    };

    let mut out = format!("SPEAK        {}", engine.label());
    let lines = [
        "Warm check one. The reactor is stable.",
        "Warm check two. Same process, second line.",
    ];
    let mut warm: Option<Warm> = None;
    for (index, line) in lines.iter().enumerate() {
        let start = Instant::now();
        speak(&engine, line, generation(), &mut warm);
        out.push_str(&format!(
            "\nline {}       {:.2}s",
            index + 1,
            start.elapsed().as_secs_f64()
        ));
    }
    drop(warm);
    out.push_str("\n             line 1 pays the voice load, line 2 is the warm cost");
    out
}

/// The speaking speed: 1.0 is Piper's own pace, less is faster. The environment
/// wins, so a script can override it; `/speed` sets the value used otherwise.
pub fn speed() -> f32 {
    if let Some(value) = std::env::var("JARVIS_PIPER_LENGTH_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<f32>().ok())
    {
        return value.clamp(0.5, 2.0);
    }
    let bits = SPEED.load(Ordering::Relaxed);
    if bits == 0 {
        DEFAULT_SPEED
    } else {
        f32::from_bits(bits).clamp(0.5, 2.0)
    }
}

/// Set the speed for later replies; clamped to a pace Piper can speak.
pub fn set_speed(value: f32) -> f32 {
    let value = value.clamp(0.5, 2.0);
    SPEED.store(value.to_bits(), Ordering::Relaxed);
    value
}

/// Zero means "not set yet"; a stored f32 could be 0.0 only if it was set so,
/// and the clamp keeps every real value away from it.
static SPEED: AtomicU32 = AtomicU32::new(0);

/// Bumped by `Speaker::stop`. A line captures the value before it is spoken,
/// so a stop in the middle of a reply ends that reply and nothing after it.
static CANCEL: AtomicU64 = AtomicU64::new(0);

fn generation() -> u64 {
    CANCEL.load(Ordering::SeqCst)
}

fn cancelled(gen: u64) -> bool {
    generation() != gen
}

fn speak(engine: &Engine, text: &str, gen: u64, warm: &mut Option<Warm>) {
    // Spoken lines are prose, not markup: drop markdown noise and newlines.
    let line = text
        .replace(['*', '`', '#'], "")
        .replace(['\n', '\r'], " ");
    let line = line.trim();
    if line.is_empty() {
        return;
    }

    match engine {
        Engine::Piper { exe, voice } => {
            let speed = speed();
            if speak_warm(exe, voice, speed, line, warm, gen) {
                return;
            }
            if cancelled(gen) {
                eprintln!("speech: stopped before the one-shot Piper");
                return;
            }
            eprintln!("speech: warm Piper unavailable, synthesizing one-shot");
            if !speak_piper(exe, voice, speed, line) && !cancelled(gen) {
                speak_sapi(line);
            }
        }
        Engine::Sapi => {
            if !cancelled(gen) {
                speak_sapi(line);
            }
        }
    }
}

/// A Piper process kept alive between replies.
///
/// `--json-input` makes it read one JSON object per line and keep going, so the
/// voice is loaded once at the first reply instead of once per reply.
struct Warm {
    child: Child,
    stdin: ChildStdin,
    seq: u64,
    /// The pace this process was started with; a change needs a new process.
    speed: f32,
}

impl Warm {
    fn start(exe: &Path, voice: &Path, speed: f32) -> Option<Self> {
        let mut command = Command::new(exe);
        command
            .arg("-m")
            .arg(voice)
            .arg("--json-input")
            .arg("--length_scale")
            .arg(format!("{speed:.2}"))
            .arg("--sentence_silence")
            .arg("0.1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        quiet(&mut command);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                eprintln!("speech: couldn't start Piper ({error})");
                return None;
            }
        };

        let (Some(stdin), Some(stderr)) = (child.stdin.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };

        // Nothing waits on this log — the wav header is the completion signal —
        // but the pipe has to be drained or a chatty Piper blocks on a full one.
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let noise = line.trim();
                if !noise.is_empty()
                    && !noise.contains("Loaded voice")
                    && !noise.contains("Initialized piper")
                {
                    eprintln!("speech: piper: {noise}");
                }
            }
        });

        Some(Self {
            child,
            stdin,
            seq: 0,
            speed,
        })
    }

    /// One line in, one played wav out. False means the process is unusable.
    /// True is also returned when the line was stopped on purpose.
    fn say(&mut self, text: &str, gen: u64) -> bool {
        self.seq += 1;
        let wav = std::env::temp_dir().join(format!(
            "jarvis-speech-{}-{}.wav",
            std::process::id(),
            self.seq
        ));
        let _ = std::fs::remove_file(&wav);

        let request = format!(
            "{{\"text\":{},\"output_file\":{}}}\n",
            json_string(text),
            json_string(&wav.display().to_string())
        );
        if self.stdin.write_all(request.as_bytes()).is_err() || self.stdin.flush().is_err() {
            return false;
        }

        // The wav says for itself when it is finished: see wait_for_wav.
        let ok = wait_for_wav(&wav, &mut self.child);
        // A stop while the wav was still being written: drop it unplayed.
        if cancelled(gen) {
            let _ = std::fs::remove_file(&wav);
            return true;
        }
        let played = ok && play(&wav);
        let _ = std::fs::remove_file(&wav);
        played
    }

}

/// Never leave a Piper process behind: dropping the warm process kills it, so a
/// stopped or abandoned answer cannot keep a voice process alive.
impl Drop for Warm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Speak through the kept-warm process, starting it on first use and replacing
/// it once when it has died or stopped answering.
fn speak_warm(
    exe: &Path,
    voice: &Path,
    speed: f32,
    text: &str,
    warm: &mut Option<Warm>,
    gen: u64,
) -> bool {
    // A speed change takes effect at once: the old process used the old pace.
    if warm.as_ref().is_some_and(|process| process.speed != speed) {
        *warm = None;
    }
    if warm.is_none() {
        *warm = Warm::start(exe, voice, speed);
    }
    if warm.as_mut().is_some_and(|process| process.say(text, gen)) {
        return true;
    }
    // A stop killed the process on purpose: don't start it again for this line.
    if cancelled(gen) {
        *warm = None;
        return true;
    }
    // Died or wedged: one fresh process, then let the caller fall back.
    *warm = Warm::start(exe, voice, speed);
    let ok = warm.as_mut().is_some_and(|process| process.say(text, gen));
    if !ok {
        *warm = None;
    }
    ok
}

/// Wait for the wav to be finished. Piper's log wording is not part of this —
/// a RIFF header whose sizes agree with the length of the file can only exist
/// once the writer has closed it, whatever the process prints.
fn wait_for_wav(wav: &Path, child: &mut Child) -> bool {
    let deadline = Instant::now() + PIPER_TIMEOUT;
    while Instant::now() < deadline {
        if complete_wav(wav) {
            return true;
        }
        match child.try_wait() {
            // It exited: one last look, in case it finished and stopped.
            Ok(Some(_)) => return complete_wav(wav),
            Ok(None) => thread::sleep(Duration::from_millis(15)),
            Err(_) => return false,
        }
    }
    eprintln!("speech: Piper took too long");
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// A wav that adds up: RIFF, WAVE, and a header size that matches the file.
fn complete_wav(wav: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(wav) else {
        return false;
    };
    let mut head = [0u8; 12];
    if file.read_exact(&mut head).is_err() {
        return false;
    }
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return false;
    }
    let riff = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
    let Ok(meta) = std::fs::metadata(wav) else {
        return false;
    };
    meta.len() > 44 && riff + 8 == meta.len()
}

/// A JSON string literal, quotes included: Piper's line protocol needs the text
/// and the Windows path escaped, backslashes in particular.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => out.push(other),
        }
    }
    format!("\"{out}\"")
}

/// Returns true only when Piper produced a wav and it was played.
fn speak_piper(exe: &Path, voice: &Path, speed: f32, text: &str) -> bool {
    let wav = std::env::temp_dir().join(format!("jarvis-speech-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&wav);

    let mut command = Command::new(exe);
    command
        .arg("-m")
        .arg(voice)
        .arg("-f")
        .arg(&wav)
        .arg("--length_scale")
        .arg(format!("{speed:.2}"))
        .arg("--sentence_silence")
        .arg("0.1")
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
         $s.Rate = 3; $s.Volume = 100; $s.Speak('{escaped}')"
    );
    powershell(&script);
}

/// The PowerShell process playing right now, so a stop can kill it.
fn playing_slot() -> &'static Mutex<Option<u32>> {
    static SLOT: OnceLock<Mutex<Option<u32>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// End one process and everything it started, sound included.
fn kill(pid: u32) {
    let mut command = Command::new("taskkill");
    command.args(["/F", "/PID", &pid.to_string()]);
    quiet(&mut command);
    // A process that already finished is not an error: the sound is gone too.
    if let Err(error) = command.output() {
        eprintln!("speech: couldn't run taskkill ({error})");
    }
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

    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            eprintln!("speech: couldn't start PowerShell: {error}");
            return false;
        }
    };

    // Publish the process while it plays, so `Speaker::stop` can end it.
    let pid = child.id();
    if let Ok(mut slot) = playing_slot().lock() {
        *slot = Some(pid);
    }
    let output = child.wait_with_output();
    if let Ok(mut slot) = playing_slot().lock() {
        if *slot == Some(pid) {
            *slot = None;
        }
    }

    match output {
        Ok(output) => {
            let noise = String::from_utf8_lossy(&output.stderr);
            let noise = noise.trim();
            if !noise.is_empty() {
                eprintln!("speech: {noise}");
            }
            output.status.success()
        }
        Err(error) => {
            eprintln!("speech: PowerShell gave no result: {error}");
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

#[cfg(test)]
mod tests {
    use super::{base64, cancelled, generation, CANCEL};
    use std::sync::atomic::Ordering;

    #[test]
    fn a_line_queued_before_a_stop_is_dropped() {
        let (tx, rx) = std::sync::mpsc::channel();
        use super::enqueue;
        assert!(enqueue(&tx, "first"));
        // The user stops before the worker reaches the line.
        super::CANCEL.fetch_add(1, Ordering::SeqCst);
        assert!(enqueue(&tx, "second"));

        let (first, first_gen) = rx.recv().unwrap();
        let (second, second_gen) = rx.recv().unwrap();
        assert_eq!(first, "first");
        assert_eq!(second, "second");
        assert!(super::cancelled(first_gen), "the queued line is stale");
        assert!(!super::cancelled(second_gen), "the new line still speaks");
    }

    #[test]
    fn stop_cancels_the_line_being_spoken() {
        let gen = generation();
        assert!(!cancelled(gen));
        CANCEL.fetch_add(1, Ordering::SeqCst);
        assert!(cancelled(gen));
        assert!(!cancelled(generation()));
    }

    #[test]
    fn encodes_base64_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}

pub fn base64(bytes: &[u8]) -> String {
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
