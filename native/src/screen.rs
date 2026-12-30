// Screen capture and display metrics, ported from the Tauri commands.
// `desktop_picture` grabbed a PNG of the primary screen and returned it as a
// data URI; here we save the PNG under ~/.jarvis and report the path, so the
// transcript doesn't carry a multi-megabyte string. The raw PNG is also
// returned by `grab` for the vision path.

use std::fs;
use std::path::PathBuf;

use screenshots::image::codecs::png::PngEncoder;
use screenshots::image::{ColorType, ImageEncoder};

pub struct Shot {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// Capture the primary screen as PNG bytes and its pixel size.
pub fn grab() -> Result<(Vec<u8>, u32, u32), String> {
    let screens = screenshots::Screen::all().map_err(|e| format!("screen enumerate failed: {e}"))?;
    let screen = screens.first().ok_or_else(|| "no screen found".to_string())?;
    let shot = screen.capture().map_err(|e| format!("capture failed: {e}"))?;
    let (w, h) = (shot.width(), shot.height());

    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(shot.as_raw(), w, h, ColorType::Rgba8)
        .map_err(|e| format!("png encode failed: {e}"))?;

    Ok((png, w, h))
}

pub fn capture() -> Result<Shot, String> {
    let (png, width, height) = grab()?;

    let dir = crate::store::folder();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("screenshot.png");
    fs::write(&path, &png).map_err(|e| format!("couldn't save screenshot ({e})"))?;

    Ok(Shot {
        path,
        width,
        height,
    })
}

/// The OCR script, baked into the exe like the setup script, so an installed
/// JARVIS does not need the source tree.
const OCR_SCRIPT: &str = include_str!("../ocr.ps1");

/// Read the text on the primary screen with the OCR engine that ships with
/// Windows: capture, then run the script and return its lines.
pub fn read_text() -> Result<String, String> {
    let shot = capture()?;
    let dir = crate::store::folder();
    let _ = fs::create_dir_all(&dir);
    let script = dir.join("ocr.ps1");
    fs::write(&script, OCR_SCRIPT).map_err(|e| format!("Couldn't write the OCR script: {e}"))?;

    let mut command = std::process::Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Path")
        .arg(&shot.path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .spawn()
        .and_then(|child| child.wait_with_output())
        .map_err(|e| format!("Couldn't start PowerShell for screen text: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if error.is_empty() {
            format!("Screen text failed (code {:?}).", output.status.code())
        } else {
            error
        });
    }
    if text.is_empty() {
        return Ok("No text was found on the screen.".to_string());
    }
    Ok(text)
}
