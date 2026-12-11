// File tools — the port of the web app's File Controller.
//
// Everything happens under one folder, %USERPROFILE%\.jarvis\files unless
// JARVIS_FILES says otherwise. Paths are taken relative to it and ".." is
// refused, so a mistaken tool call cannot reach the rest of the disk.

use std::path::{Component, Path, PathBuf};

pub fn root() -> PathBuf {
    let dir = match std::env::var_os("JARVIS_FILES") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => crate::store::folder().join("files"),
    };
    // A first /ls must not fail just because nothing has been written yet.
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// A path inside the file area. Empty means the root itself.
fn resolve(path: &str) -> Result<PathBuf, String> {
    let base = root();
    let mut out = base.clone();
    for part in Path::new(path.trim()).components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            Component::ParentDir => return Err("I can't leave the file folder.".to_string()),
            Component::RootDir | Component::Prefix(_) => {
                return Err("Give a path inside the file folder, not a full one.".to_string())
            }
        }
    }
    Ok(out)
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
    std::fs::rename(&from, &to).map_err(|e| format!("Couldn't rename: {e}"))?;
    Ok(format!("Renamed {} to {}.", show(&from), show(&to)))
}

pub fn delete(path: &str) -> Result<String, String> {
    let path = resolve(path)?;
    if path == root() {
        return Err("I won't delete the whole file folder.".to_string());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(&path).map_err(|e| format!("Couldn't delete: {e}"))?;
        return Ok(format!("Deleted folder {}.", show(&path)));
    }
    std::fs::remove_file(&path).map_err(|e| format!("Couldn't delete: {e}"))?;
    Ok(format!("Deleted {}.", show(&path)))
}
