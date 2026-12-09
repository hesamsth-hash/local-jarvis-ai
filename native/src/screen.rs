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
