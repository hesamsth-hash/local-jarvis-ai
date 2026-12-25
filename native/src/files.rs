// File tools — the port of the web app's File Controller.
//
// Short paths live under one default folder, the user's Desktop, so a file
// JARVIS writes ("pong.html") is easy to find. JARVIS_FILES overrides it.
// A home folder with no Desktop falls back to %USERPROFILE%\.jarvis\files.
// ".." is refused, so a mistaken tool call cannot wander by guesswork.

use std::path::{Component, Path, PathBuf};

pub fn root() -> PathBuf {
    let dir = match std::env::var_os("JARVIS_FILES") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => default_folder(),
    };
    // A first /ls must not fail just because nothing has been written yet.
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The user's Desktop when it exists, else the old .jarvis\files folder.
fn default_folder() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(home) = home {
        let desktop = home.join("Desktop");
        if desktop.is_dir() {
            return desktop;
        }
    }
    crate::store::folder().join("files")
}

/// The full path for a short name in the default folder, for `open`:
/// "pong.html" finds ...\Desktop\pong.html. None for a full path or a URL.
pub fn short_path(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.contains("://") {
        return None;
    }
    let raw = Path::new(name);
    if raw.is_absolute() || name.contains(':') {
        return None;
    }
    resolve(name).ok()
}

/// A path. A full one such as `D:\shots` or `C:\Users\me\notes.txt` is taken as
/// it is, so any drive can be worked on; a short one sits under the file folder.
/// `..` is refused in both forms, so a path cannot wander by guesswork.
fn resolve(path: &str) -> Result<PathBuf, String> {
    let raw = Path::new(path.trim());
    if raw
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("I can't use \"..\" in a path.".to_string());
    }
    if raw.is_absolute() {
        return Ok(raw.to_path_buf());
    }
    let mut out = root();
    for part in raw.components() {
        if let Component::Normal(name) = part {
            out.push(name);
        }
    }
    Ok(out)
}

/// Places a wrong finger can erase a system with; refused even by an absolute
/// path.
fn protected(path: &Path) -> bool {
    // The JARVIS file folder sits under the user profile, so it must stay
    // usable even though the profile itself is guarded.
    if path.starts_with(root()) {
        return false;
    }
    let text = path.display().to_string().to_lowercase();
    // Drop the drive letter, so C:/Windows and D:/Windows compare the same.
    let tail = match text.split_once(":\\") {
        Some((_, rest)) => format!("\\{rest}"),
        None => text,
    };
    let tail = tail.trim_end_matches('\\');
    [
        "\\windows",
        "\\program files",
        "\\program files (x86)",
        "\\programdata",
        "\\users",
    ]
    .iter()
    .any(|guard| tail == *guard || tail.starts_with(&format!("{guard}\\")))
}

fn show(path: &Path) -> String {
    let base = root();
    match path.strip_prefix(&base) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".to_string(),
        Ok(rest) => rest.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

pub fn list(dir: &str) -> Result<String, String> {
    let path = resolve(dir)?;
    let entries = std::fs::read_dir(&path).map_err(|e| format!("Couldn't list {}: {e}", show(&path)))?;
    let mut names: Vec<String> = Vec::new();
    let mut folders = 0;
    let mut files = 0;
    for entry in entries.flatten() {
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let name = entry.file_name().to_string_lossy().to_string();
        if is_dir {
            folders += 1;
            names.push(format!("{name}/"));
        } else {
            files += 1;
            let size = meta.map(|m| m.len()).unwrap_or(0);
            names.push(format!("{name}  ({} bytes)", size));
        }
    }
    names.sort();
    if names.is_empty() {
        return Ok(format!("{} is empty.", show(&path)));
    }
    Ok(format!(
        "{} — {folders} folders, {files} files:\n{}",
        show(&path),
        names.join("\n")
    ))
}

pub fn read(path: &str) -> Result<String, String> {
    let path = resolve(path)?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("Couldn't read {}: {e}", show(&path)))?;
    let total = text.chars().count();
    let mut out: String = text.chars().take(20_000).collect();
    if total > 20_000 {
        out.push_str(&format!("\n… ({total} characters, cut at 20000)"));
    }
    Ok(out)
}

pub fn write(path: &str, text: &str) -> Result<String, String> {
    let path = resolve(path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't make the folder: {e}"))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("Couldn't write {}: {e}", show(&path)))?;
    Ok(format!("Wrote {} ({} bytes).", show(&path), text.len()))
}

pub fn rename(from: &str, to: &str) -> Result<String, String> {
    let from = resolve(from)?;
    let to = resolve(to)?;
    if !from.exists() {
        return Err(format!("There is no {}.", show(&from)));
    }
    match std::fs::rename(&from, &to) {
        Ok(()) => Ok(format!("Moved {} to {}.", show(&from), show(&to))),
        Err(_) => {
            // Across two drives a rename cannot work, so copy, then drop the old.
            copy(&from.display().to_string(), &to.display().to_string())?;
            delete(&from.display().to_string())?;
            Ok(format!("Moved {} to {} (copied across drives).", show(&from), show(&to)))
        }
    }
}

/// Copy a file, or a whole folder with what is inside it.
pub fn copy(from: &str, to: &str) -> Result<String, String> {
    let from = resolve(from)?;
    let to = resolve(to)?;
    if !from.exists() {
        return Err(format!("There is no {}.", show(&from)));
    }
    if from.is_dir() {
        copy_dir(&from, &to).map_err(|e| format!("Couldn't copy the folder: {e}"))?;
        return Ok(format!("Copied folder {} to {}.", show(&from), show(&to)));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't make the folder: {e}"))?;
    }
    let bytes = std::fs::copy(&from, &to).map_err(|e| format!("Couldn't copy: {e}"))?;
    Ok(format!("Copied {} to {} ({bytes} bytes).", show(&from), show(&to)))
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn delete(path: &str) -> Result<String, String> {
    let path = resolve(path)?;
    if path == root() || path.parent().is_none() {
        return Err("I won't delete a whole drive or the whole file folder.".to_string());
    }
    if protected(&path) {
        return Err(format!("{} is a system folder, so I won't touch it.", path.display()));
    }
    if path.is_dir() {
        std::fs::remove_dir_all(&path).map_err(|e| format!("Couldn't delete: {e}"))?;
        return Ok(format!("Deleted folder {}.", show(&path)));
    }
    std::fs::remove_file(&path).map_err(|e| format!("Couldn't delete: {e}"))?;
    Ok(format!("Deleted {}.", show(&path)))
}
