//! Wake the recorder when the desk changes.
//!
//! Windows listens for `WM_DISPLAYCHANGE`, `WM_DEVICECHANGE`, and session
//! lock/unlock. macOS listens for display reconfiguration. Both also set a
//! flag the engine polls, so a missed message is caught within a second.

use std::sync::atomic::{AtomicBool, Ordering};

static DIRTY: AtomicBool = AtomicBool::new(false);
static POWER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn start() {
    #[cfg(windows)]
    windows::spawn();
    #[cfg(target_os = "macos")]
    macos::register();
}

pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::SeqCst)
}

pub fn take_power() -> Option<recorder_core::PowerEvent> {
    match POWER.swap(0, Ordering::SeqCst) {
        1 => Some(recorder_core::PowerEvent::Lock),
        2 => Some(recorder_core::PowerEvent::Unlock),
        3 => Some(recorder_core::PowerEvent::Suspend),
        4 => Some(recorder_core::PowerEvent::Resume),
        _ => None,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn store_power(code: u8) {
    POWER.store(code, Ordering::SeqCst);
    DIRTY.store(true, Ordering::SeqCst);
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn mark() {
    DIRTY.store(true, Ordering::SeqCst);
}

#[cfg(windows)]
mod windows {
    use super::mark;
    use std::ffi::c_void;

    const WM_DISPLAYCHANGE: u32 = 0x007E;
    const WM_DEVICECHANGE: u32 = 0x0219;
    const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
    const WM_POWERBROADCAST: u32 = 0x0218;
    const PBT_APMSUSPEND: usize = 0x0004;
    const PBT_APMRESUMESUSPEND: usize = 0x0007;
    const WTS_SESSION_LOCK: usize = 0x7;
    const WTS_SESSION_UNLOCK: usize = 0x8;
    const NOTIFY_FOR_THIS_SESSION: u32 = 0;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: isize,
        icon: isize,
        cursor: isize,
        background: isize,
        menu_name: *const u16,
        class_name: *const u16,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            window: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: *mut c_void,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
    }

    #[link(name = "wtsapi32")]
    extern "system" {
        fn WTSRegisterSessionNotification(hwnd: isize, flags: u32) -> i32;
    }

    #[repr(C)]
    struct Msg {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    pub fn spawn() {
        let _ = std::thread::Builder::new()
            .name("display-watch".into())
            .spawn(|| unsafe { pump() });
    }

    unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
        if msg == WM_WTSSESSION_CHANGE && wparam == WTS_SESSION_LOCK {
            super::store_power(1);
        } else if msg == WM_WTSSESSION_CHANGE && wparam == WTS_SESSION_UNLOCK {
            super::store_power(2);
        } else if msg == WM_POWERBROADCAST && wparam == PBT_APMSUSPEND {
            super::store_power(3);
        } else if msg == WM_POWERBROADCAST && wparam == PBT_APMRESUMESUSPEND {
            super::store_power(4);
        } else if msg == WM_DISPLAYCHANGE || msg == WM_DEVICECHANGE {
            mark();
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe fn pump() {
        let class_name: Vec<u16> = "BerryWorkflowRecorderDisplays\0".encode_utf16().collect();
        let class = WndClassW {
            style: 0,
            wnd_proc: Some(wnd_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance: 0,
            icon: 0,
            cursor: 0,
            background: 0,
            menu_name: std::ptr::null(),
            class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            crate::logutil::log("display watch could not register a window class");
            return;
        }
        // A hidden top-level window, not a message-only one. Display and
        // device broadcasts are delivered to top-level windows.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
        );
        if hwnd == 0 {
            crate::logutil::log("display watch could not create a message window");
            return;
        }
        if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
            crate::logutil::log("display watch could not register for session lock");
        }
        let mut msg = Msg {
            hwnd: 0,
            message: 0,
            wparam: 0,
            lparam: 0,
            time: 0,
            pt_x: 0,
            pt_y: 0,
        };
        loop {
            let status = GetMessageW(&mut msg, 0, 0, 0);
            if status == 0 || status == -1 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::mark;
    use std::ffi::c_void;

    type Callback = extern "C" fn(u32, u32, *mut c_void);

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGDisplayRegisterReconfigurationCallback(callback: Callback, user: *mut c_void) -> i32;
    }

    extern "C" fn changed(_display: u32, _flags: u32, _user: *mut c_void) {
        mark();
    }

    pub fn register() {
        let status = unsafe { CGDisplayRegisterReconfigurationCallback(changed, std::ptr::null_mut()) };
        if status != 0 {
            crate::logutil::log(&format!("display watch callback was refused ({status})"));
        }
    }
}
