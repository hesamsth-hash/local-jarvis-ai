// Tray icon and menu.
//
// A hidden message-only window on its own thread owns the tray icon, so the
// console window keeps its normal winit message loop. Left click asks the app
// to come to the front; right click offers Open and Quit. The app polls
// `take_command` once a frame and calls `shutdown` on exit.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Command {
    Show,
    Quit,
}

static SHOW: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
static WINDOW: OnceLock<usize> = OnceLock::new();

/// Start the tray icon. A failure leaves the app working without it.
pub fn spawn() {
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new()
            .name("jarvis-tray".to_string())
            .spawn(|| win::run());
    }
}

/// What the tray asked for since the last call, if anything.
pub fn take_command() -> Option<Command> {
    if QUIT.swap(false, Ordering::SeqCst) {
        Some(Command::Quit)
    } else if SHOW.swap(false, Ordering::SeqCst) {
        Some(Command::Show)
    } else {
        None
    }
}

/// Remove the icon and end the tray thread.
pub fn shutdown() {
    #[cfg(windows)]
    {
        if let Some(&hwnd) = WINDOW.get() {
            unsafe { win::post_close(hwnd as win::Hwnd) };
        }
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::Ordering;
    use std::sync::OnceLock;

    pub type Hwnd = *mut c_void;
    type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc: Option<WndProc>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: Hwnd,
        icon: Hwnd,
        cursor: Hwnd,
        background: Hwnd,
        menu_name: *const u16,
        class_name: *const u16,
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: Hwnd,
        id: u32,
        flags: u32,
        callback_message: u32,
        icon: Hwnd,
        tip: [u16; 128],
        state: u32,
        state_mask: u32,
        info: [u16; 256],
        version: u32,
        info_title: [u16; 64],
        info_flags: u32,
        guid_item: [u8; 16],
        balloon_icon: Hwnd,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: Point,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hwnd;
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: Hwnd,
            instance: Hwnd,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn LoadIconW(instance: Hwnd, name: *const u16) -> Hwnd;
        fn LoadImageW(
            instance: Hwnd,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> Hwnd;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn CreatePopupMenu() -> Hwnd;
        fn AppendMenuW(menu: Hwnd, flags: u32, id: usize, text: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: Hwnd,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: Hwnd,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(menu: Hwnd) -> i32;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *mut NotifyIconDataW) -> i32;
    }

    const NIM_ADD: u32 = 0;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 1;
    const NIF_ICON: u32 = 2;
    const NIF_TIP: u32 = 4;
    const WM_DESTROY: u32 = 2;
    const WM_CLOSE: u32 = 0x0010;
    const WM_NULL: u32 = 0;
    const WM_COMMAND: u32 = 0x0111;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONUP: u32 = 0x0205;
    const TRAY_MESSAGE: u32 = 0x8000 + 1; // WM_APP + 1
    const IDI_APPLICATION: *const u16 = 32512 as *const u16;
    const MF_STRING: u32 = 0;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_NONOTIFY: u32 = 0x0080;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_BOTTOMALIGN: u32 = 0x0020;
    const ID_OPEN: usize = 1;
    const ID_QUIT: usize = 2;

    /// Posted by Explorer when the taskbar is (re)created: the icon is added
    /// again then, so it survives an Explorer restart.
    static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub unsafe fn post_close(hwnd: Hwnd) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }

    /// The JARVIS logo that ships inside this exe. It is written once to
    /// %USERPROFILE%\.jarvis and loaded from there; the Windows default icon
    /// is the fallback if that fails.
    fn tray_icon() -> Hwnd {
        const ICON: &[u8] = include_bytes!("../icons/jarvis.ico");
        const IMAGE_ICON: u32 = 1;
        const LR_LOADFROMFILE: u32 = 0x0010;
        let folder = crate::store::folder();
        let path = folder.join("jarvis.ico");
        let _ = std::fs::create_dir_all(&folder);
        if std::fs::write(&path, ICON).is_ok() {
            let file = wide(&path.to_string_lossy());
            let loaded = unsafe {
                LoadImageW(ptr::null_mut(), file.as_ptr(), IMAGE_ICON, 32, 32, LR_LOADFROMFILE)
            };
            if !loaded.is_null() {
                return loaded;
            }
        }
        unsafe { LoadIconW(ptr::null_mut(), IDI_APPLICATION) }
    }

    fn add_icon(hwnd: Hwnd) {
        let mut data = NotifyIconDataW {
            cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
            hwnd,
            id: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback_message: TRAY_MESSAGE,
            icon: tray_icon(),
            tip: [0; 128],
            state: 0,
            state_mask: 0,
            info: [0; 256],
            version: 0,
            info_title: [0; 64],
            info_flags: 0,
            guid_item: [0; 16],
            balloon_icon: ptr::null_mut(),
        };
        let tip: Vec<u16> = "JARVIS - Local Console".encode_utf16().collect();
        for (slot, ch) in data.tip.iter_mut().zip(tip) {
            *slot = ch;
        }
        unsafe { Shell_NotifyIconW(NIM_ADD, &mut data) };
    }

    fn remove_icon(hwnd: Hwnd) {
        let mut data = NotifyIconDataW {
            cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
            hwnd,
            id: 1,
            flags: 0,
            callback_message: 0,
            icon: ptr::null_mut(),
            tip: [0; 128],
            state: 0,
            state_mask: 0,
            info: [0; 256],
            version: 0,
            info_title: [0; 64],
            info_flags: 0,
            guid_item: [0; 16],
            balloon_icon: ptr::null_mut(),
        };
        unsafe { Shell_NotifyIconW(NIM_DELETE, &mut data) };
    }

    fn choose(id: usize) {
        match id {
            ID_OPEN => {
                super::SHOW.store(true, Ordering::SeqCst);
            }
            ID_QUIT => {
                super::QUIT.store(true, Ordering::SeqCst);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == TRAY_MESSAGE {
            match lparam as u32 & 0xFFFF {
                WM_LBUTTONUP => {
                    super::SHOW.store(true, Ordering::SeqCst);
                }
                WM_RBUTTONUP => {
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        let open = wide("Open JARVIS");
                        let quit = wide("Quit JARVIS");
                        AppendMenuW(menu, MF_STRING, ID_OPEN, open.as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_QUIT, quit.as_ptr());
                        let mut at = Point { x: 0, y: 0 };
                        GetCursorPos(&mut at);
                        // Without taking the foreground the menu does not close
                        // when the user clicks somewhere else.
                        SetForegroundWindow(hwnd);
                        let picked = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_BOTTOMALIGN,
                            at.x,
                            at.y,
                            0,
                            hwnd,
                            ptr::null(),
                        );
                        DestroyMenu(menu);
                        PostMessageW(hwnd, WM_NULL, 0, 0);
                        choose(picked as usize);
                    }
                }
                _ => {}
            }
            return 0;
        }
        if msg == WM_COMMAND {
            choose(wparam & 0xFFFF);
            return 0;
        }
        if TASKBAR_CREATED.get() == Some(&msg) {
            add_icon(hwnd);
            return 0;
        }
        if msg == WM_CLOSE {
            DestroyWindow(hwnd);
            return 0;
        }
        if msg == WM_DESTROY {
            remove_icon(hwnd);
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    pub fn run() {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            if created != 0 {
                let _ = TASKBAR_CREATED.set(created);
            }
            let class_name = wide("JarvisTrayWindow");
            let class = WndClassW {
                style: 0,
                wnd_proc: Some(window_proc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: ptr::null_mut(),
                cursor: ptr::null_mut(),
                background: ptr::null_mut(),
                menu_name: ptr::null(),
                class_name: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return;
            }
            let title = wide("JARVIS tray");
            // HWND_MESSAGE (-3) makes it a message-only window: no taskbar
            // button, no focus, just messages.
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                (-3isize) as Hwnd,
                ptr::null_mut(),
                instance,
                ptr::null_mut(),
            );
            if hwnd.is_null() {
                return;
            }
            let _ = super::WINDOW.set(hwnd as usize);
            add_icon(hwnd);
            let mut msg = Msg {
                hwnd: ptr::null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                point: Point { x: 0, y: 0 },
            };
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
