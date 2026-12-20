// In-app updates.
//
// Every push to main publishes one rolling GitHub release, tag "latest", with
// two files: version.txt (the commit the exe was built from) and
// jarvis-native.exe. The app compares version.txt with the commit it was
// built from, downloads the new exe when they differ, swaps it in and
// restarts. A local build reports "dev" and is never offered an update.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The commit this exe was built from; "dev" for a local build.
pub const BUILD: &str = env!("JARVIS_BUILD");
const RELEASE: &str = "https://github.com/hesamsth-hash/local-jarvis-ai/releases/download/latest";

/// A short name for the build, for the panel.
pub fn label() -> String {
    if BUILD == "dev" || BUILD.is_empty() {
        "dev build".to_string()
    } else {
        BUILD.chars().take(7).collect()
    }
}

/// True when the remote build differs from this one. A dev build is never
/// offered an update, and a value that is not a commit is ignored.
pub fn is_newer(local: &str, remote: &str) -> bool {
    let remote = remote.trim();
    if local == "dev" || local.is_empty() || remote.len() < 7 {
        return false;
    }
    let prefix: String = local.chars().take(7).collect();
    !remote.starts_with(&prefix)
}

/// Ask GitHub for the newest build on main. `Ok(Some(sha))` means an update is
/// ready to download; `Ok(None)` means this build is current.
pub fn check() -> Result<Option<String>, String> {
    if BUILD == "dev" || BUILD.is_empty() {
        return Ok(None);
    }
    let remote = curl_text(&format!("{RELEASE}/version.txt"))?;
    let remote = remote.trim().to_string();
    if remote.len() < 7 || !remote.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("The update server sent an unexpected answer.".to_string());
    }
    Ok(is_newer(BUILD, &remote).then_some(remote))
}

/// Download the new exe next to this one. Nothing is replaced yet.
pub fn download() -> Result<PathBuf, String> {
    let current = std::env::current_exe()
        .map_err(|e| format!("Can't find where JARVIS runs from: {e}"))?;
    let dir = current
        .parent()
        .ok_or_else(|| "Can't find the JARVIS folder.".to_string())?;
    let target = sibling(&current, ".new");
    let _ = std::fs::remove_file(&target);
    let status = Command::new("curl.exe")
        .args(["-fsSL", "-m", "300", "-o"])
        .arg(&target)
        .arg(format!("{RELEASE}/jarvis-native.exe"))
        .status()
        .map_err(|e| format!("curl is missing, so the update can't be downloaded ({e})."))?;
    if !status.success() {
        let _ = std::fs::remove_file(&target);
        return Err("The update download failed. Check your internet and try again.".to_string());
    }
    // A cut-off download or an error page is not an exe; refuse to install it.
    let good = std::fs::read(&target)
        .map(|bytes| bytes.len() > 1_000_000 && bytes.starts_with(b"MZ"))
        .unwrap_or(false);
    if !good {
        let _ = std::fs::remove_file(&target);
        return Err("The downloaded file is not a JARVIS exe. Nothing was changed.".to_string());
    }
    Ok(target)
}

/// Swap the downloaded exe in, start it, and let the caller close this one.
/// Windows lets a running exe be renamed, so the old one moves aside first;
/// `clean_old` deletes it on the next start.
pub fn install(new_exe: &Path) -> Result<(), String> {
    let current = std::env::current_exe()
        .map_err(|e| format!("Can't find the running JARVIS: {e}"))?;
    let old = sibling(&current, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&current, &old)
        .map_err(|e| format!("Windows did not let JARVIS replace itself: {e}"))?;
    if let Err(e) = std::fs::rename(new_exe, &current) {
        let _ = std::fs::rename(&old, &current);
        return Err(format!("The update could not be put in place: {e}"));
    }
    Command::new(&current).spawn().map_err(|e| {
        format!("The update is installed, but JARVIS did not restart ({e}).")
    })?;
    Ok(())
}

/// Delete the previous exe left by an update.
pub fn clean_old() {
    if let Ok(current) = std::env::current_exe() {
        let _ = std::fs::remove_file(sibling(&current, ".old"));
    }
}

fn sibling(current: &Path, suffix: &str) -> PathBuf {
    let mut name = current.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(suffix);
    current.with_file_name(name)
}

fn curl_text(url: &str) -> Result<String, String> {
    let out = Command::new("curl.exe")
        .args(["-fsSL", "-m", "15", url])
        .output()
        .map_err(|e| format!("curl is missing ({e})."))?;
    if !out.status.success() {
        return Err("Can't reach the update server. Check your internet.".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_build_hashes() {
        // A dev build is never told to update.
        assert!(!is_newer("dev", "1234567890abcdef"));
        // The same build is current.
        assert!(!is_newer("1234567890abcdef", "1234567890abcdef"));
        assert!(!is_newer("1234567890abcdef", "1234567"));
        // A different commit on main is an update.
        assert!(is_newer("1234567890abcdef", "abcdef1234567890"));
        // A value too short to be a commit is ignored.
        assert!(!is_newer("1234567890abcdef", "abc"));
    }
}
