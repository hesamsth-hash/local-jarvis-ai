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
//             %USERPROFILE%\.jarvis\models\en_GB-alan-medium.onnx    (male, British)
//             %USERPROFILE%\.jarvis\models\en_US-lessac-medium.onnx  (female, older setup)
//             %USERPROFILE%\.jarvis\models\en_US-ljspeech-medium.onnx  (female, older)
//             length_scale 0.85 — a little faster than normal, the way JARVIS talks
//
// The side panel picks the voice and the speed. A voice or speed picked there
// is saved in config.json and restarts the warm Piper at once; the `/speed`
// command still works too.
//
// Install all of it with one command:
//   powershell -ExecutionPolicy Bypass -File native\setup-voice.ps1
//
// Piper and SAPI both run as child processes, so the UI thread never blocks:
// lines are queued to one worker thread that makes the wavs in order. A second
// thread plays each wav through the Windows sound API, so it starts with no
// pause, and the next sentence is made while the current one is heard.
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
use std::sync::mpsc::{channel, Receiver, Sender};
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
        let (wavs, wav_rx) = channel::<(PathBuf, u64)>();
        // One thread turns text into wavs, a second plays them in order, so the
        // next sentence is made while this one is heard and no silence falls
        // between them.
        thread::spawn(move || play_loop(wav_rx));
        thread::spawn(move || {
            let mut engine = engine;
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
                // A voice picked in the panel takes effect on the next line.
                if let Engine::Piper { voice, .. } = &mut engine {
                    if let Some(now) = piper_voice() {
                        *voice = now;
                    }
                }
                speak(&engine, &text, queued_at, &mut warm, &wavs);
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

    /// What the readout shows, e.g. "piper · en_GB-alan-medium". Read fresh
    /// each time, so a voice picked in the panel shows at once.
    pub fn label(&self) -> String {
        match detect() {
            Some(engine) => engine.label(),
            None => self.label.clone(),
        }
    }

    /// Stop the answer that is being spoken now, and skip what follows it.
    /// Queued lines from before the stop are dropped. The next `say` speaks.
    pub fn stop(&self) {
        // Bump first: a line that is still synthesising must not start playing.
        CANCEL.fetch_add(1, Ordering::SeqCst);
        #[cfg(windows)]
        winmm::silence();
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
    Some(piper().unwrap_or(Engine::Sapi))
}

/// The configured Piper, if both the exe and the model are really there.
fn piper() -> Option<Engine> {
    let exe = piper_exe()?;
    let voice = piper_voice()?;
    Some(Engine::Piper { exe, voice })
}

/// What the VOICE panel needs to set speech up in one click: is Piper ready,
/// and if not, what is missing.
pub fn piper_status() -> (bool, String) {
    match piper() {
        Some(Engine::Piper { voice, .. }) => {
            let name = voice
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("voice");
            (true, format!("Piper ready · {name}"))
        }
        _ => {
            if piper_exe().is_some() {
                (false, "Voice model missing (Piper found)".to_string())
            } else {
                (false, "Piper not installed".to_string())
            }
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Extra folders that may hold Piper and its voice models. `JARVIS_PIPER_DIR`
/// is a `;`-separated list, so a machine-specific place such as D:\Apps\piper
/// lives in the environment and never in the code. `JARVIS_PIPER` also counts
/// when it names a folder.
fn extra_piper_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(list) = piper_dir_setting() {
        for entry in std::env::split_paths(&list) {
            if entry.is_dir() && !dirs.contains(&entry) {
                dirs.push(entry);
            }
        }
    }
    if let Some(dir) = std::env::var_os("JARVIS_PIPER").map(PathBuf::from) {
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The `JARVIS_PIPER_DIR` value, read once and kept. Windows keeps a user's
/// environment in the registry. A program started before the variable was set
/// (a launcher, an editor) gets no copy of it, so when the process has no value
/// the saved one is read too. That way the panel sees the same voices as a
/// fresh command line, even when JARVIS was started from an old shell.
fn piper_dir_setting() -> Option<std::ffi::OsString> {
    static SAVED: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    SAVED.get_or_init(saved_piper_dir).clone()
}

fn saved_piper_dir() -> Option<std::ffi::OsString> {
    if let Some(value) = std::env::var_os("JARVIS_PIPER_DIR") {
        return Some(value);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // reg.exe is part of Windows and prints one line per value:
        //     JARVIS_PIPER_DIR    REG_SZ    D:\Apps\piper
        let output = std::process::Command::new("reg")
            .args(["query", "HKCU\\Environment", "/v", "JARVIS_PIPER_DIR"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let Some(rest) = line.trim().strip_prefix("JARVIS_PIPER_DIR") else {
                continue;
            };
            let Some(value) = rest.trim().strip_prefix("REG_SZ") else {
                continue;
            };
            let value = value.trim();
            if !value.is_empty() {
                return Some(std::ffi::OsString::from(value));
            }
        }
    }
    None
}

fn piper_exe() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("JARVIS_PIPER").map(PathBuf::from) {
        if path.is_file() {
            candidates.push(path);
        } else {
            candidates.push(path.join("piper.exe"));
            candidates.push(path.join("piper").join("piper.exe"));
            candidates.push(path.join("piper_windows_amd64").join("piper.exe"));
        }
    }
    if let Some(home) = home() {
        // The 2023.11 windows zip unpacks to piper\piper.exe; the setup
        // script flattens it to .jarvis\piper\piper.exe.
        let base = home.join(".jarvis").join("piper");
        candidates.push(base.join("piper.exe"));
        candidates.push(base.join("piper").join("piper.exe"));
        candidates.push(base.join("piper_windows_amd64").join("piper.exe"));
    }
    for dir in extra_piper_dirs() {
        candidates.push(dir.join("piper.exe"));
        candidates.push(dir.join("piper").join("piper.exe"));
        candidates.push(dir.join("piper_windows_amd64").join("piper.exe"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn piper_voice() -> Option<PathBuf> {
    // A voice picked in the panel wins, then the environment, then the
    // defaults. Alan is the male British voice, close to JARVIS. The older
    // female voices stay as fallbacks, so installs that only have them keep
    // speaking. Ryan is not used: its sounds need a newer Piper than the one
    // this app ships with.
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(chosen) = VOICE.lock().ok().and_then(|chosen| chosen.clone()) {
        candidates.push(chosen);
    }
    if let Some(path) = std::env::var_os("JARVIS_PIPER_VOICE").map(PathBuf::from) {
        candidates.push(path);
    }
    let names = [
        "en_GB-northern_english_male-medium.onnx",
        "en_GB-alan-medium.onnx",
        "en_US-lessac-medium.onnx",
        "en_US-ljspeech-medium.onnx",
        "en_US-hfc_male-medium.onnx",
    ];
    if let Some(home) = home() {
        let base = home.join(".jarvis");
        for name in names {
            for folder in ["models", "voices", "piper"] {
                candidates.push(base.join(folder).join(name));
            }
        }
    }
    for dir in extra_piper_dirs() {
        for name in names {
            candidates.push(dir.join(name));
            candidates.push(dir.join("models").join(name));
            candidates.push(dir.join("voices").join(name));
        }
    }
    // Piper needs the config beside the model; half a voice doesn't work.
    candidates
        .into_iter()
        .find(|path| path.is_file() && with_json(path).is_file())
}

/// The voice picked in the panel; None follows the environment and defaults.
static VOICE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Pick a voice for later replies; None goes back to the default order.
pub fn set_voice(path: Option<PathBuf>) {
    if let Ok(mut chosen) = VOICE.lock() {
        *chosen = path;
    }
}

/// The voice in use now, as the path of its .onnx model.
pub fn current_voice() -> Option<PathBuf> {
    piper_voice()
}

/// One installed Piper voice, with a short name for the panel.
#[derive(Clone)]
pub struct Voice {
    pub name: String,
    pub label: String,
    pub path: PathBuf,
}

fn add_voices_in(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("onnx")
            && path.is_file()
            && with_json(&path).is_file()
            && !found.contains(&path)
        {
            found.push(path);
        }
    }
}

/// Every installed Piper voice that has its config beside it, sorted by name.
pub fn voices() -> Vec<Voice> {
    let mut found: Vec<PathBuf> = Vec::new();
    if let Some(path) = piper_voice() {
        found.push(path);
    }
    if let Some(base) = home().map(|home| home.join(".jarvis")) {
        for folder in ["models", "voices", "piper"] {
            add_voices_in(&base.join(folder), &mut found);
        }
    }
    for dir in extra_piper_dirs() {
        add_voices_in(&dir, &mut found);
        for folder in ["models", "voices"] {
            add_voices_in(&dir.join(folder), &mut found);
        }
    }
    let mut list: Vec<Voice> = found
        .into_iter()
        .map(|path| {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("voice")
                .to_string();
            let label = match name.as_str() {
                "en_GB-alan-medium" => "Alan · British male".to_string(),
                "en_GB-northern_english_male-medium" => "Northern · British male".to_string(),
                "en_US-hfc_male-medium" => "HFC · US male".to_string(),
                "en_US-ryan-high" => "Ryan · US male".to_string(),
                "en_US-lessac-medium" => "Lessac · US female".to_string(),
                "en_US-ljspeech-medium" => "LJSpeech · US female".to_string(),
                "en_GB-alba-medium" => "Alba · Scottish female".to_string(),
                _ => name.clone(),
            };
            Voice { name, label, path }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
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
             en_GB-alan-medium.onnx)",
        ),
    }
    out.push_str(&format!("\nlength_scale {:.2}", speed()));
    out
}

/// `--voice-test`: speak two short lines and six long ones, one sentence at a
/// time the way the window does it, timing each, so the pacing can be measured
/// without a mic or a model behind it.
pub fn self_test() -> String {
    let Some(engine) = detect() else {
        return "SPEAK        none".to_string();
    };

    let mut out = format!("SPEAK        {}", engine.label());
    let lines = [
        "Warm check one. The reactor is stable.",
        "Warm check two. Same process, second line.",
        "The reactor core is stable and holding at ninety four percent efficiency, with no unusual drift in the magnetic field.",
        "Cooling loop two is running slightly warmer than the rest, so I have moved some of the load to loop three for balance.",
        "The local model answered the last six questions in under a second each, which is well inside the limit we set together.",
        "Network traffic looks normal, and the backup job you scheduled finished at three in the morning without any errors at all.",
        "Memory use is at five gigabytes of sixteen, so there is plenty of room if you want to load a larger model this evening.",
        "I will keep watching the temperature, and I will tell you at once if it rises above the line we agreed on last week.",
    ];
    let mut warm: Option<Warm> = None;
    let mut audio = 0.0;
    let mut synth = 0.0;
    for (index, line) in lines.iter().enumerate() {
        let made = Instant::now();
        let wav = match &engine {
            Engine::Piper { exe, voice } => {
                speak_warm(exe, voice, speed(), line, &mut warm)
                    .or_else(|| synth_piper(exe, voice, speed(), line))
            }
            Engine::Sapi => None,
        };
        let made = made.elapsed().as_secs_f64();
        synth += made;
        match wav {
            Some(wav) => {
                let seconds = wav_seconds(&wav);
                audio += seconds;
                let played = Instant::now();
                play(&wav);
                let total = played.elapsed().as_secs_f64();
                let _ = std::fs::remove_file(&wav);
                out.push_str(&format!(
                    "\nline {}  audio {:5.2}s  made {:4.2}s  played {:5.2}s  gap {:4.2}s",
                    index + 1,
                    seconds,
                    made,
                    total,
                    (total - seconds).max(0.0)
                ));
            }
            None => {
                let played = Instant::now();
                speak_sapi(line);
                out.push_str(&format!(
                    "\nline {}  sapi voice  {:5.2}s",
                    index + 1,
                    played.elapsed().as_secs_f64()
                ));
            }
        }
    }
    drop(warm);
    out.push_str(&format!(
        "\n             audio {audio:.2}s, made {synth:.2}s ({:.2}x real time)",
        synth / audio.max(0.01)
    ));
    out
}

/// Length of a RIFF wav in seconds, read from its header.
fn wav_seconds(wav: &Path) -> f64 {
    let Ok(bytes) = std::fs::read(wav) else {
        return 0.0;
    };
    if bytes.len() < 44 {
        return 0.0;
    }
    let rate = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]) as f64;
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]);
        if id == b"data" {
            return size as f64 / rate.max(1.0);
        }
        at += 8 + size as usize;
    }
    0.0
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

fn speak(
    engine: &Engine,
    text: &str,
    gen: u64,
    warm: &mut Option<Warm>,
    out: &Sender<(PathBuf, u64)>,
) {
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
            if let Some(wav) = speak_warm(exe, voice, speed, line, warm) {
                queue_wav(out, wav, gen);
                return;
            }
            if cancelled(gen) {
                eprintln!("speech: stopped before the one-shot Piper");
                return;
            }
            eprintln!("speech: warm Piper unavailable, synthesizing one-shot");
            match synth_piper(exe, voice, speed, line) {
                Some(wav) => queue_wav(out, wav, gen),
                None if !cancelled(gen) => speak_sapi(line),
                None => {}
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
    /// The voice this process was started with; a change needs a new process.
    voice: PathBuf,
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
            voice: voice.to_path_buf(),
        })
    }

    /// One line in, one finished wav out. None means the process is unusable.
    fn synth(&mut self, text: &str) -> Option<PathBuf> {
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
            return None;
        }

        // The wav says for itself when it is finished: see wait_for_wav.
        if wait_for_wav(&wav, &mut self.child) {
            Some(wav)
        } else {
            let _ = std::fs::remove_file(&wav);
            None
        }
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
) -> Option<PathBuf> {
    // A speed or voice change takes effect at once: the old process used the old one.
    if warm
        .as_ref()
        .is_some_and(|process| process.speed != speed || process.voice != voice)
    {
        *warm = None;
    }
    if warm.is_none() {
        *warm = Warm::start(exe, voice, speed);
    }
    if let Some(wav) = warm.as_mut().and_then(|process| process.synth(text)) {
        return Some(wav);
    }
    // Died or wedged: one fresh process, then let the caller fall back.
    *warm = Warm::start(exe, voice, speed);
    let wav = warm.as_mut().and_then(|process| process.synth(text));
    if wav.is_none() {
        *warm = None;
    }
    wav
}

/// Hand a finished wav to the player, unless the reply was stopped meanwhile.
fn queue_wav(out: &Sender<(PathBuf, u64)>, wav: PathBuf, gen: u64) {
    if cancelled(gen) || out.send((wav.clone(), gen)).is_err() {
        let _ = std::fs::remove_file(&wav);
    }
}

/// Play the wavs in the order they were made, and delete each after it ends.
fn play_loop(rx: Receiver<(PathBuf, u64)>) {
    while let Ok((wav, gen)) = rx.recv() {
        if !cancelled(gen) && !play(&wav) {
            eprintln!("speech: couldn't play {}", wav.display());
        }
        let _ = std::fs::remove_file(&wav);
    }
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

/// One-shot Piper, for when the warm process died: returns the finished wav.
fn synth_piper(exe: &Path, voice: &Path, speed: f32, text: &str) -> Option<PathBuf> {
    static ONESHOT: AtomicU64 = AtomicU64::new(0);
    let wav = std::env::temp_dir().join(format!(
        "jarvis-speech-{}-once-{}.wav",
        std::process::id(),
        ONESHOT.fetch_add(1, Ordering::Relaxed)
    ));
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
            return None;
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
        return None;
    }
    if !wav.is_file() {
        eprintln!("speech: Piper produced no audio");
        return None;
    }
    Some(wav)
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

/// Play one wav and return when it has ended. The Windows sound API does this
/// in the calling thread; a PowerShell start costs about 1.9 s on this machine,
/// which would be that much silence before every sentence. Anything the API
/// refuses still gets played the PowerShell way.
fn play(wav: &Path) -> bool {
    #[cfg(windows)]
    if winmm::play(wav) {
        return true;
    }
    let path = wav.display().to_string().replace('\'', "''");
    let script = format!("$p = New-Object System.Media.SoundPlayer '{path}'; $p.PlaySync()");
    powershell(&script)
}

/// The sound API, called directly: no helper process, no start-up pause.
#[cfg(windows)]
mod winmm {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u16, module: *const u16, flags: u32) -> i32;
    }

    const SND_FILENAME: u32 = 0x0002_0000;
    const SND_SYNC: u32 = 0x0000;
    const SND_NODEFAULT: u32 = 0x0002;

    pub fn play(path: &Path) -> bool {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            PlaySoundW(
                wide.as_ptr(),
                std::ptr::null(),
                SND_FILENAME | SND_SYNC | SND_NODEFAULT,
            ) != 0
        }
    }

    /// Cut whatever is playing now.
    pub fn silence() {
        unsafe {
            PlaySoundW(std::ptr::null(), std::ptr::null(), 0);
        }
    }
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
