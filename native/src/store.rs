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

// ---------------- key vault ----------------
//
// Brain keys live in Windows Credential Manager, one entry per brain address,
// so config.json never holds a secret in plain text. When the vault cannot be
// reached (another OS, or a locked store), the key is written to config.json
// the old way, so speech and chat keep working.

#[cfg(windows)]
mod vault {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    #[allow(dead_code)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct CredentialW {
        flags: u32,
        kind: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
        fn CredReadW(
            target: *const u16,
            kind: u32,
            flags: u32,
            credential: *mut *mut CredentialW,
        ) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The vault entry name for one brain address.
    fn target(name: &str) -> String {
        format!("JARVIS:llm_key:{name}")
    }

    pub fn put(name: &str, secret: &str) -> bool {
        let mut target = wide(&target(name));
        let mut user = wide("jarvis");
        let mut blob: Vec<u8> = secret
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let cred = CredentialW {
            flags: 0,
            kind: CRED_TYPE_GENERIC,
            target_name: target.as_mut_ptr(),
            comment: ptr::null_mut(),
            last_written: FileTime { low: 0, high: 0 },
            credential_blob_size: blob.len() as u32,
            credential_blob: blob.as_mut_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: ptr::null_mut(),
            target_alias: ptr::null_mut(),
            user_name: user.as_mut_ptr(),
        };
        unsafe { CredWriteW(&cred, 0) != 0 }
    }

    pub fn get(name: &str) -> Option<String> {
        let target = wide(&target(name));
        let mut cred: *mut CredentialW = ptr::null_mut();
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) };
        if ok == 0 || cred.is_null() {
            return None;
        }
        let result = unsafe {
            let c = &*cred;
            let bytes = if c.credential_blob_size == 0 || c.credential_blob.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(c.credential_blob, c.credential_blob_size as usize)
            };
            let mut units = Vec::with_capacity(bytes.len() / 2);
            for pair in bytes.chunks_exact(2) {
                units.push(u16::from_le_bytes([pair[0], pair[1]]));
            }
            String::from_utf16(&units).ok()
        };
        unsafe { CredFree(cred as *mut c_void) };
        result
    }

    pub fn delete(name: &str) -> bool {
        let target = wide(&target(name));
        unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 }
    }
}

#[cfg(not(windows))]
#[allow(dead_code)]
mod vault {
    pub fn put(_name: &str, _secret: &str) -> bool {
        false
    }
    pub fn get(_name: &str) -> Option<String> {
        None
    }
    pub fn delete(_name: &str) -> bool {
        true
    }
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

/// Where the window sat when the app last closed, in screen pixels: outer
/// position (so the title bar is included), inner size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Read a saved window rect; a size below the app's minimum or a wild position
/// is ignored, so a bad value can never leave the window off screen.
fn read_window(value: &Value) -> Option<WindowRect> {
    let window = value.get("window")?;
    let number = |key: &str| window.get(key).and_then(Value::as_f64).map(|v| v as f32);
    let (x, y, w, h) = (number("x")?, number("y")?, number("w")?, number("h")?);
    if !(900.0..=10000.0).contains(&w) || !(620.0..=10000.0).contains(&h) {
        return None;
    }
    if x.abs() > 20000.0 || y.abs() > 20000.0 {
        return None;
    }
    Some(WindowRect { x, y, w, h })
}

/// What the console remembers about itself. Empty fields mean "not set here",
/// which leaves the environment (`JARVIS_LLM_URL`, `JARVIS_LLM_MODEL`) in
/// charge — the same rule the rest of the app follows.
#[derive(Clone, Default)]
pub struct Settings {
    pub speech_on: bool,
    /// Read out a whole long answer instead of its first few sentences.
    pub speech_full: bool,
    pub llm_url: Option<String>,
    pub llm_model: Option<String>,
    /// One bearer token per brain address, so a key is only ever sent to the
    /// brain it was entered for.
    pub llm_keys: BTreeMap<String, String>,
    /// Piper's speaking speed: 1.0 normal, less is faster.
    pub speed: Option<f32>,
    /// The Piper voice picked in the panel (the .onnx path).
    pub voice: Option<String>,
    /// The window size and position from the last run.
    pub window: Option<WindowRect>,
}

impl Settings {
    pub fn load() -> Self {
        let mut settings = Settings {
            speech_on: true,
            speech_full: false,
            ..Settings::default()
        };
        let Some(value) = read("config.json") else {
            return settings;
        };
        if let Some(on) = value.get("speech_on").and_then(Value::as_bool) {
            settings.speech_on = on;
        }
        if let Some(full) = value.get("speech_full").and_then(Value::as_bool) {
            settings.speech_full = full;
        }
        settings.llm_url = text_field(&value, "llm_url");
        settings.llm_model = text_field(&value, "llm_model");
        // Brain addresses whose keys sit in the vault.
        let mut hosts: Vec<String> = Vec::new();
        if let Some(list) = value.get("llm_key_hosts").and_then(Value::as_array) {
            for item in list {
                if let Some(host) = item.as_str().filter(|h| !h.is_empty()) {
                    hosts.push(host.to_string());
                }
            }
        }
        // Keys still in plain text (an older config): move them to the vault.
        let mut plain: Vec<(String, String)> = Vec::new();
        if let Some(map) = value.get("llm_keys").and_then(Value::as_object) {
            for (address, key) in map {
                if let Some(key) = key.as_str().map(str::trim).filter(|k| !k.is_empty()) {
                    plain.push((address.clone(), key.to_string()));
                }
            }
        }
        // An older config kept a single key: it belongs to the brain saved there.
        if plain.is_empty() {
            if let (Some(key), Some(address)) = (text_field(&value, "llm_key"), &settings.llm_url)
            {
                plain.push((address.clone(), key));
            }
        }
        let mut moved = false;
        for (address, key) in plain {
            if vault::put(&address, &key) {
                if !hosts.contains(&address) {
                    hosts.push(address.clone());
                }
                moved = true;
            }
            settings.llm_keys.insert(address, key);
        }
        for host in &hosts {
            if let Some(key) = vault::get(host) {
                settings.llm_keys.insert(host.clone(), key);
            }
        }
        settings.speed = value.get("speed").and_then(Value::as_f64).map(|v| v as f32);
        settings.voice = text_field(&value, "voice");
        settings.window = read_window(&value);
        if moved {
            settings.save();
        }
        settings
    }

    pub fn save(&self) {
        // Each key goes to the vault. If the vault refuses one, that key is
        // written to config.json the old way, so it is never lost.
        let mut hosts: Vec<String> = Vec::new();
        let mut plain: BTreeMap<String, String> = BTreeMap::new();
        for (address, key) in &self.llm_keys {
            if vault::put(address, key) {
                hosts.push(address.clone());
            } else {
                plain.insert(address.clone(), key.clone());
            }
        }
        write(
            "config.json",
            &json!({
                "version": 1,
                "speech_on": self.speech_on,
                "speech_full": self.speech_full,
                "llm_url": self.llm_url,
                "llm_model": self.llm_model,
                "llm_key_hosts": hosts,
                "llm_keys": plain,
                "speed": self.speed,
                "voice": self.voice,
                "window": self.window.map(|rect| json!({
                    "x": rect.x,
                    "y": rect.y,
                    "w": rect.w,
                    "h": rect.h,
                })),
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
                vault::delete(address);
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

#[cfg(test)]
mod tests {
    use super::{read_window, WindowRect};
    use serde_json::json;

    #[test]
    fn reads_a_sane_window_rect_and_rejects_a_bad_one() {
        let ok = json!({"window": {"x": 100.0, "y": 80.0, "w": 1280.0, "h": 860.0}});
        assert_eq!(
            read_window(&ok),
            Some(WindowRect { x: 100.0, y: 80.0, w: 1280.0, h: 860.0 })
        );
        // Smaller than the app allows: not restored.
        let tiny = json!({"window": {"x": 0.0, "y": 0.0, "w": 10.0, "h": 10.0}});
        assert_eq!(read_window(&tiny), None);
        assert_eq!(read_window(&json!({})), None);
    }
}
