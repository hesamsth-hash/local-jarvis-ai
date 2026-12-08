// Screen capture and display metrics, ported from the Tauri commands.
// `desktop_picture` grabbed a PNG of the primary screen and returned it as a
// data URI; here we save the PNG under ~/.jarvis and report the path, so the
// transcript doesn't carry a multi-megabyte string.

use std::fs;
use std::path::PathBuf;

use screenshots::image::codecs::png::PngEncoder;
use screenshots::image::{ExtendedColorType, ImageEncoder};

pub struct Shot {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

pub fn capture() -> Result<Shot, String> {
    let screens = screenshots::Screen::all().map_err(|e| format!("screen enumerate failed: {e}"))?;
    let screen = screens.first().ok_or_else(|| "no screen found".to_string())?;
    let shot = screen.capture().map_err(|e| format!("capture failed: {e}"))?;
    let (w, h) = (shot.width(), shot.height());

    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(shot.as_raw(), w, h, ExtendedColorType::Rgba8)
        .map_err(|e| format!("png encode failed: {e}"))?;

    let dir = crate::store::folder();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("screenshot.png");
    fs::write(&path, &png).map_err(|e| format!("couldn't save screenshot ({e})"))?;

    Ok(Shot {
        path,
        width: w,
        height: h,
    })
}

pub fn metrics_via_enigo(state: &crate::input::InputState) -> Result<(i32, i32), String> {
    state.main_display()
}
