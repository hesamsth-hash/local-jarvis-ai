// Global push-to-talk: hold Ctrl+Space even when another window has the
// keyboard. The console window still sees the keys itself through egui; this
// only adds the same hold while JARVIS is in the background, so the talk key
// works from any app without registering a system-wide shortcut.

#[cfg(windows)]
mod win {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }

    const VK_CONTROL: i32 = 0x11;
    const VK_SPACE: i32 = 0x20;

    fn down(key: i32) -> bool {
        // The high bit means the key is held now.
        unsafe { (GetAsyncKeyState(key) as u16 & 0x8000) != 0 }
    }

    pub fn talk_key_down() -> bool {
        down(VK_CONTROL) && down(VK_SPACE)
    }
}

/// True while Ctrl+Space is held anywhere on the desktop.
pub fn talk_key_down() -> bool {
    #[cfg(windows)]
    {
        win::talk_key_down()
    }
    #[cfg(not(windows))]
    {
        false
    }
}
