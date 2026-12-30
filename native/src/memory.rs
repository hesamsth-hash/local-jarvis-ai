// Long-term memory — the port of the web app's Remember/Memory tools.
//
// Facts are short lines of plain text in %USERPROFILE%\.jarvis\memory.json, so
// they survive restarts and can be edited by hand. Writes go through a temp file
// first, the same way the settings and transcript are written.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn path() -> PathBuf {
    crate::store::folder().join("memory.json")
}

fn load() -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .get("facts")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str())
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn save(facts: &[String]) {
    let target = path();
    let temp = target.with_extension("json.tmp");
    let _ = std::fs::write(&temp, json!({ "version": 1, "facts": facts }).to_string());
    if std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    let mut slot = lock();
    slot.0 = Instant::now();
    slot.1 = facts.to_vec();
}

static CACHE: OnceLock<Mutex<(Instant, Vec<String>)>> = OnceLock::new();

fn lock() -> std::sync::MutexGuard<'static, (Instant, Vec<String>)> {
    CACHE
        .get_or_init(|| Mutex::new((Instant::now(), Vec::new())))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// The panel asks for the count and the newest facts on every frame, so the file
/// is read at most once a second instead of sixty times.
fn cached() -> Vec<String> {
    let mut slot = lock();
    if slot.0.elapsed() > Duration::from_secs(1) {
        slot.1 = load();
        slot.0 = Instant::now();
    }
    slot.1.clone()
}

/// Keep a fact. The same line is not stored twice.
pub fn remember(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return "Nothing to remember.".to_string();
    }
    let mut facts = load();
    if facts.iter().any(|fact| fact.eq_ignore_ascii_case(text)) {
        return format!("I already know that: {text}");
    }
    facts.push(text.to_string());
    save(&facts);
    let noun = if facts.len() == 1 { "fact" } else { "facts" };
    format!("Saved to memory ({} {noun}).", facts.len())
}

/// Find the facts that contain the query, case-insensitive. No query lists all.
pub fn recall(query: &str) -> String {
    let facts = load();
    if facts.is_empty() {
        return "Memory is empty.".to_string();
    }
    let needle = query.trim().to_lowercase();
    let found: Vec<&String> = if needle.is_empty() {
        facts.iter().collect()
    } else {
        facts
            .iter()
            .filter(|fact| fact.to_lowercase().contains(&needle))
            .collect()
    };
    if found.is_empty() {
        return format!("Nothing in memory about \"{query}\".");
    }
    let mut out = String::new();
    for fact in found {
        out.push_str("- ");
        out.push_str(fact);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// Drop every fact that contains the text.
pub fn forget(text: &str) -> String {
    let needle = text.trim().to_lowercase();
    if needle.is_empty() {
        return "Usage: /forget <words>".to_string();
    }
    let facts = load();
    let kept: Vec<String> = facts
        .iter()
        .filter(|fact| !fact.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    let gone = facts.len() - kept.len();
    if gone == 0 {
        return format!("Nothing in memory about \"{text}\".");
    }
    save(&kept);
    format!("Forgot {gone}. {} left.", kept.len())
}

/// Change the fact at `index` (from `all()`) to new text. The same words are
/// kept once, so an edit cannot make a duplicate.
pub fn edit(index: usize, text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return "A fact cannot be empty.".to_string();
    }
    let mut facts = load();
    if index >= facts.len() {
        return "That fact is not there any more.".to_string();
    }
    if facts
        .iter()
        .enumerate()
        .any(|(i, fact)| i != index && fact.eq_ignore_ascii_case(text))
    {
        return format!("That fact is already in memory: {text}");
    }
    facts[index] = text.to_string();
    save(&facts);
    "Fact saved.".to_string()
}

/// Drop the fact at `index` (from `all()`).
pub fn remove(index: usize) -> String {
    let mut facts = load();
    if index >= facts.len() {
        return "That fact is not there any more.".to_string();
    }
    facts.remove(index);
    save(&facts);
    format!("Removed. {} left.", facts.len())
}

pub fn count() -> usize {
    cached().len()
}

/// Every fact, oldest first, for the facts window.
pub fn all() -> Vec<String> {
    cached()
}

/// The newest facts, for the panel.
pub fn recent(n: usize) -> Vec<String> {
    let facts = cached();
    facts.iter().rev().take(n).cloned().collect()
}
