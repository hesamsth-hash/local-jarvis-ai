// OS input simulation, ported from the Tauri commands. The enigo instance is
// kept alive between calls so a drag or a typed sentence doesn't pay the
// setup cost each time.

use std::sync::Mutex;

use enigo::{Keyboard, Mouse};

pub struct InputState(Mutex<Option<enigo::Enigo>>);

impl InputState {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn with<F, T>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut enigo::Enigo) -> Result<T, String>,
    {
        let mut guard = self.0.lock().map_err(|_| "input lock poisoned".to_string())?;
        if guard.is_none() {
            let enigo = enigo::Enigo::new(&enigo::Settings::default())
                .map_err(|e| format!("input init failed: {e}"))?;
            *guard = Some(enigo);
        }
        f(guard.as_mut().unwrap())
    }

    pub fn move_mouse(&self, x: i32, y: i32, relative: bool) -> Result<String, String> {
        self.with(|enigo| {
            let coord = if relative {
                enigo::Coordinate::Rel
            } else {
                enigo::Coordinate::Abs
            };
            enigo
                .move_mouse(x, y, coord)
                .map_err(|e| e.to_string())?;
            Ok(format!("Mouse moved to ({x}, {y})."))
        })
    }

    pub fn click(&self, button: &str, kind: &str) -> Result<String, String> {
        use enigo::{Button, Direction};
        self.with(|enigo| {
            let btn = match button {
                "right" => Button::Right,
                "middle" => Button::Middle,
                _ => Button::Left,
            };
            let dir = match kind {
                "down" => Direction::Press,
                "up" => Direction::Release,
                _ => Direction::Click,
            };
            enigo.button(btn, dir).map_err(|e| e.to_string())?;
            Ok(format!("{kind} {button} click sent."))
        })
    }

    pub fn scroll(&self, amount: i32) -> Result<String, String> {
        self.with(|enigo| {
            enigo
                .scroll(amount, enigo::Axis::Vertical)
                .map_err(|e| e.to_string())?;
            Ok(format!("Scrolled {amount}."))
        })
    }

    pub fn key(&self, key: &str) -> Result<String, String> {
        use enigo::Key;
        self.with(|enigo| {
            const SPECIAL: &[(&str, Key)] = &[
                ("enter", Key::Return),
                ("tab", Key::Tab),
                ("escape", Key::Escape),
                ("space", Key::Space),
                ("backspace", Key::Backspace),
                ("delete", Key::Delete),
                ("up", Key::UpArrow),
                ("down", Key::DownArrow),
                ("left", Key::LeftArrow),
                ("right", Key::RightArrow),
                ("home", Key::Home),
                ("end", Key::End),
                ("pageup", Key::PageUp),
                ("pagedown", Key::PageDown),
                ("f4", Key::F4),
                ("f5", Key::F5),
                ("f11", Key::F11),
                ("volumeup", Key::VolumeUp),
                ("volumedown", Key::VolumeDown),
                ("volumemute", Key::VolumeMute),
                ("medianext", Key::MediaNextTrack),
                ("mediaprev", Key::MediaPrevTrack),
                ("mediaplaypause", Key::MediaPlayPause),
                ("printscreen", Key::Other(0x2C)),
                ("insert", Key::Insert),
                ("capslock", Key::CapsLock),
                ("numlock", Key::Numlock),
                ("meta", Key::Meta),
                ("shift", Key::Shift),
                ("control", Key::Control),
                ("alt", Key::Alt),
            ];
            let lower = key.to_lowercase();
            for (name, k) in SPECIAL {
                if lower == *name {
                    enigo
                        .key(*k, enigo::Direction::Click)
                        .map_err(|e| e.to_string())?;
                    return Ok(format!("Pressed {name}."));
                }
            }
            let mut chars = key.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                enigo
                    .key(enigo::Key::Unicode(c), enigo::Direction::Click)
                    .map_err(|e| e.to_string())?;
                return Ok(format!("Pressed {c}."));
            }
            enigo.text(key).map_err(|e| e.to_string())?;
            Ok(format!("Typed \"{key}\"."))
        })
    }

    pub fn type_text(&self, text: &str) -> Result<String, String> {
        self.with(|enigo| {
            enigo.text(text).map_err(|e| e.to_string())?;
            Ok(format!("Typed {} characters.", text.chars().count()))
        })
    }

    pub fn main_display(&self) -> Result<(i32, i32), String> {
        self.with(|enigo| {
            let (w, h) = enigo.main_display().map_err(|e| e.to_string())?;
            Ok((w, h))
        })
    }

    pub fn drag(
        &self,
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        steps: Option<i32>,
    ) -> Result<String, String> {
        use enigo::{Button, Direction};
        let steps = steps.unwrap_or(25).clamp(2, 200);
        self.with(|enigo| {
            enigo
                .move_mouse(from_x, from_y, enigo::Coordinate::Abs)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(80));
            enigo
                .button(Button::Left, Direction::Press)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(80));
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let x = from_x + ((to_x - from_x) as f32 * t) as i32;
                let y = from_y + ((to_y - from_y) as f32 * t) as i32;
                enigo
                    .move_mouse(x, y, enigo::Coordinate::Abs)
                    .map_err(|e| e.to_string())?;
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
            enigo
                .button(Button::Left, Direction::Release)
                .map_err(|e| e.to_string())?;
            Ok(format!("Dragged ({from_x},{from_y}) -> ({to_x},{to_y})."))
        })
    }

    pub fn draw(&self, points: Vec<(i32, i32)>) -> Result<String, String> {
        use enigo::{Button, Direction};
        if points.len() < 2 {
            return Err("need at least 2 points".into());
        }
        self.with(|enigo| {
            let (sx, sy) = points[0];
            enigo
                .move_mouse(sx, sy, enigo::Coordinate::Abs)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(80));
            enigo
                .button(Button::Left, Direction::Press)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(80));
            for (x, y) in points.iter().skip(1) {
                enigo
                    .move_mouse(*x, *y, enigo::Coordinate::Abs)
                    .map_err(|e| e.to_string())?;
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
            enigo
                .button(Button::Left, Direction::Release)
                .map_err(|e| e.to_string())?;
            Ok(format!("Drew a path through {} points.", points.len()))
        })
    }

    pub fn double_click(&self) -> Result<String, String> {
        use enigo::{Button, Direction};
        self.with(|enigo| {
            enigo
                .button(Button::Left, Direction::Click)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(60));
            enigo
                .button(Button::Left, Direction::Click)
                .map_err(|e| e.to_string())?;
            Ok("Double clicked.".into())
        })
    }
}
