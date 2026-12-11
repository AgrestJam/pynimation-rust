// Low-level Windows glue: UTF-8/VT console, window size, Ctrl+C, WinMM audio.
// No external crates: everything below is plain `std` + `extern "system"`.

use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
mod imp {
    use super::STOP;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::atomic::Ordering;

    type Handle = isize;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Csbi {
        size: Coord,
        cursor: Coord,
        attributes: u16,
        window: SmallRect,
        max_window: Coord,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(id: u32) -> Handle;
        fn GetConsoleScreenBufferInfo(h: Handle, p: *mut Csbi) -> i32;
        fn GetConsoleMode(h: Handle, m: *mut u32) -> i32;
        fn SetConsoleMode(h: Handle, m: u32) -> i32;
        fn SetConsoleOutputCP(cp: u32) -> i32;
        fn SetConsoleCP(cp: u32) -> i32;
        fn SetConsoleCtrlHandler(f: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32;
    }

    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> i32 {
        STOP.store(true, Ordering::SeqCst);
        // Returning non-zero swallows Ctrl+C so we can clean up (cursor, audio).
        1
    }

    pub fn init() {
        unsafe {
            let out = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut mode = 0u32;
            if GetConsoleMode(out, &mut mode) != 0 {
                SetConsoleMode(out, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
            let inp = GetStdHandle(STD_INPUT_HANDLE);
            let mut imode = 0u32;
            if GetConsoleMode(inp, &mut imode) != 0 {
                SetConsoleMode(inp, imode);
            }
            SetConsoleOutputCP(65001);
            SetConsoleCP(65001);
            SetConsoleCtrlHandler(Some(ctrl_handler), 1);
        }
    }

    pub fn term_size() -> (u16, u16) {
        unsafe {
            let h = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut info = Csbi::default();
            if GetConsoleScreenBufferInfo(h, &mut info) != 0 {
                let w = (info.window.right - info.window.left + 1).max(1) as u16;
                let hh = (info.window.bottom - info.window.top + 1).max(1) as u16;
                return (w, hh);
            }
        }
        super::fallback_size()
    }

    pub fn play_sound(path: &Path) -> bool {
        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        const SND_ASYNC: u32 = 0x0001;
        const SND_NODEFAULT: u32 = 0x0002;
        const SND_FILENAME: u32 = 0x0002_0000;
        unsafe {
            PlaySoundW(
                wide.as_ptr(),
                0,
                SND_ASYNC | SND_NODEFAULT | SND_FILENAME,
            ) != 0
        }
    }

    pub fn stop_sound() {
        unsafe {
            PlaySoundW(std::ptr::null(), 0, 0);
        }
    }
}

fn fallback_size() -> (u16, u16) {
    let w = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100u16);
    let h = std::env::var("LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30u16);
    (w.max(20), h.max(10))
}

pub fn init() {
    #[cfg(windows)]
    imp::init();
}

pub fn term_size() -> (u16, u16) {
    #[cfg(windows)]
    {
        imp::term_size()
    }
    #[cfg(not(windows))]
    {
        fallback_size()
    }
}

pub fn play_sound(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        imp::play_sound(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

pub fn stop_sound() {
    #[cfg(windows)]
    imp::stop_sound();
}

pub fn stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

pub fn reset_stop() {
    STOP.store(false, Ordering::SeqCst);
}
