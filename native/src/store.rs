// Settings and transcript, kept between runs.
//
// Both live beside the models in %USERPROFILE%\.jarvis as plain JSON, so they
// can be read, edited or deleted by hand: config.json for what the app should
// remember about itself, history.json for the conversation. Every write goes to
// a temporary file first and is then renamed over the old one, so a crash or a
// half-finished write can never leave a truncated config or transcript behind.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};

/// `%USERPROFILE%\.jarvis`, the same folder the models and Piper live in.
pub fn folder() -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    PathBuf::from(home).join(".jarvis")
}

fn path(name: &str) -> PathBuf {
    folder().join(name)
}

fn read(name: &str) -> Option<Value> {
    let text = std::fs::read_to_string(path(name)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write(name: &str, value: &Value) {
    let target = path(name);
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let temp = target.with_extension("json.tmp");
    if let Err(error) = std::fs::write(&temp, value.to_string()) {
        eprintln!("store: couldn't write {} ({error})", temp.display());
        return;
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        eprintln!("store: couldn't replace {} ({error})", target.display());
        let _ = std::fs::remove_file(&temp);
    }
}

// ---------------- Settings ----------------

/// What the console remembers about itself. Empty fields mean "not set here",
/// which leaves the environment (`JARVIS_LLM_URL`, `JARVIS_LLM_MODEL`) in
/// charge — the same rule the rest of the app follows.
#[derive(Clone, Default)]
pub struct Settings {
    pub speech_on: bool,
    pub llm_url: Option<String>,
    pub llm_model: Option<String>,
    /// One bearer token per brain address, so a key is only ever sent to the
    /// brain it was entered for.
    pub llm_keys: BTreeMap<String, String>,
    /// Piper's speaking speed: 1.0 normal, less is faster.
    pub speed: Option<f32>,
    /// The Piper voice picked in the panel (the .onnx path).
    pub voice: Option<String>,
}

impl Settings {
    pub fn load() -> Self {
        let mut settings = Settings {
            speech_on: true,
            ..Settings::default()
        };
        let Some(value) = read("config.json") else {
            return settings;
        };
        if let Some(on) = value.get("speech_on").and_then(Value::as_bool) {
            settings.speech_on = on;
        }
        settings.llm_url = text_field(&value, "llm_url");
        settings.llm_model = text_field(&value, "llm_model");
        if let Some(map) = value.get("llm_keys").and_then(Value::as_object) {
            for (address, key) in map {
                if let Some(key) = key.as_str().map(str::trim).filter(|k| !k.is_empty()) {
                    settings.llm_keys.insert(address.clone(), key.to_string());
                }
            }
        }
        // An older config kept a single key: it belongs to the brain saved there.
        if settings.llm_keys.is_empty() {
            if let (Some(key), Some(address)) = (text_field(&value, "llm_key"), &settings.llm_url)
            {
                settings.llm_keys.insert(address.clone(), key);
            }
        }
        settings.speed = value.get("speed").and_then(Value::as_f64).map(|v| v as f32);
        settings.voice = text_field(&value, "voice");
        settings
    }

    pub fn save(&self) {
        write(
            "config.json",
            &json!({
                "version": 1,
                "speech_on": self.speech_on,
                "llm_url": self.llm_url,
                "llm_model": self.llm_model,
                "llm_keys": self.llm_keys,
                "speed": self.speed,
                "voice": self.voice,
            }),
        );
    }

    /// The key saved for one brain address.
    pub fn key_for(&self, address: &str) -> Option<String> {
        self.llm_keys.get(address).cloned()
    }

    /// Save a key for one brain address; None forgets it.
    pub fn set_key(&mut self, address: &str, key: Option<String>) {
        match key.map(|key| key.trim().to_string()).filter(|k| !k.is_empty()) {
            Some(key) => {
                self.llm_keys.insert(address.to_string(), key);
            }
            None => {
                self.llm_keys.remove(address);
            }
        }
    }
}

/// A string field, with blanks treated as absent.
fn text_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

// ---------------- Transcript ----------------

/// One line of the conversation, as shown and as saved.
pub struct Turn {
    pub from_user: bool,
    pub text: String,
    pub error: bool,
}

/// The saved conversation, oldest first. A missing or unreadable file is simply
/// an empty conversation — a corrupt transcript must never stop the app opening.
pub fn load_history() -> Vec<Turn> {
    let Some(value) = read("history.json") else {
        return Vec::new();
    };
    let Some(list) = value.get("turns").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let text = item.get("text")?.as_str()?.to_string();
            if text.is_empty() {
                return None;
            }
            Some(Turn {
                from_user: item
                    .get("from_user")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                text,
                error: item.get("error").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

pub fn save_history(turns: &[Turn]) {
    let list: Vec<Value> = turns
        .iter()
        .map(|turn| {
            json!({
                "from_user": turn.from_user,
                "text": turn.text,
                "error": turn.error,
            })
        })
        .collect();
    write("history.json", &json!({ "version": 1, "turns": list }));
}
