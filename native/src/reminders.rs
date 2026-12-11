// Reminders — the port of the web app's Reminder tool.
//
// Each reminder is a line of text and a due time in seconds. A worker thread
// wakes every twenty seconds, fires the ones that are due as system tray
// notifications and drops them, so they survive a restart of the console.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

fn path() -> PathBuf {
    crate::store::folder().join("reminders.json")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load() -> Vec<(String, u64)> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .get("items")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    let text = item.get("text")?.as_str()?.trim().to_string();
                    let due = item.get("due")?.as_u64()?;
                    Some((text, due))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn save(items: &[(String, u64)]) {
    let target = path();
    let temp = target.with_extension("json.tmp");
    let list: Vec<Value> = items
        .iter()
        .map(|(text, due)| json!({ "text": text, "due": due }))
        .collect();
    let _ = std::fs::write(&temp, json!({ "version": 1, "items": list }).to_string());
    if std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

/// "in 25 minutes", "in 2 hours", "now".
fn when(due: u64) -> String {
    let at = now();
    if due <= at {
        return "now".to_string();
    }
    let left = due - at;
    if left < 60 {
        format!("in {left} seconds")
    } else if left < 120 {
        "in 1 minute".to_string()
    } else if left < 5400 {
        format!("in {} minutes", (left + 30) / 60)
    } else if left < 7200 {
        "in 1 hour".to_string()
    } else {
        format!("in {} hours", (left + 1800) / 3600)
    }
}

/// Add a reminder that is due in `minutes` minutes (0 is allowed: "in a moment").
pub fn add(text: &str, minutes: i64) -> String {
    let text = text.trim();
    if text.is_empty() {
        return "Usage: /remind <minutes> <text>".to_string();
    }
    let minutes = minutes.max(0);
    let due = now() + (minutes as u64) * 60;
    let mut items = load();
    items.push((text.to_string(), due));
    items.sort_by_key(|(_, due)| *due);
    save(&items);
    format!("Reminder set: {text} ({})", when(due))
}

pub fn list() -> String {
    let items = load();
    if items.is_empty() {
        return "No reminders.".to_string();
    }
    let mut out = String::new();
    for (text, due) in items {
        out.push_str(&format!("- {text} ({})\n", when(due)));
    }
    out.trim_end().to_string()
}

/// Fire the due reminders as notifications, every twenty seconds, forever.
pub fn spawn() {
    thread::spawn(|| loop {
        thread::sleep(Duration::from_secs(20));
        let items = load();
        if items.is_empty() {
            continue;
        }
        let at = now();
        let mut pending: Vec<(String, u64)> = Vec::new();
        let mut fired = false;
        for (text, due) in items {
            if due <= at {
                if let Err(error) = crate::shell::notify("Reminder", &text) {
                    eprintln!("reminders: {error}");
                }
                fired = true;
            } else {
                pending.push((text, due));
            }
        }
        if fired {
            save(&pending);
        }
    });
}
