//! Wake the recorder when the desk changes.
//!
//! Windows listens for `WM_DISPLAYCHANGE`, `WM_DEVICECHANGE`, session
//! lock/unlock, classic sleep, and Modern Standby. Connected standby does not
//! deliver `PBT_APMSUSPEND` to a normal window, but it does turn the panel off
//! and it does notify `PowerRegisterSuspendResumeNotification`. macOS listens
//! for display reconfiguration and lock/sleep. The engine polls the flags, so
//! a missed message is caught within a second.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static DIRTY: AtomicBool = AtomicBool::new(false);
static LOCKED: AtomicBool = AtomicBool::new(false);
static SLEEPING: AtomicBool = AtomicBool::new(false);
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
/// Increments each time a hold begins, including a hold that is over before
/// the engine thread runs again after a freeze.
static SUSPEND_GEN: AtomicU64 = AtomicU64::new(0);

pub fn suspend_generation() -> u64 {
    SUSPEND_GEN.load(Ordering::SeqCst)
}

pub fn start() {
    #[cfg(windows)]
    windows::spawn();
    #[cfg(target_os = "macos")]
    macos::register();
}

pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::SeqCst)
}

pub fn observed_power() -> recorder_core::OsPower {
    #[cfg(any(windows, target_os = "macos"))]
    {
        recorder_core::OsPower::Known(power_flags())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        recorder_core::OsPower::Unknown
    }
}

pub fn power_flags() -> recorder_core::PowerFlags {
    recorder_core::PowerFlags {
        locked: LOCKED.load(Ordering::SeqCst),
        sleeping: SLEEPING.load(Ordering::SeqCst),
        display_off: DISPLAY_OFF.load(Ordering::SeqCst),
    }
}

fn note_hold_edge(now_held: bool, was_held: bool) {
    if now_held && !was_held {
        SUSPEND_GEN.fetch_add(1, Ordering::SeqCst);
    }
    DIRTY.store(true, Ordering::SeqCst);
}

fn set_locked(locked: bool) {
    let previous = LOCKED.swap(locked, Ordering::SeqCst);
    if previous != locked {
        note_hold_edge(locked, previous);
        crate::logutil::log(if locked {
            "power: lock"
        } else {
            "power: unlock"
        });
    }
}

fn set_sleeping(sleeping: bool) {
    let previous = SLEEPING.swap(sleeping, Ordering::SeqCst);
    if previous != sleeping {
        note_hold_edge(sleeping, previous);
        crate::logutil::log(if sleeping {
            "power: sleep"
        } else {
            "power: wake"
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn set_display_off(off: bool) {
    let previous = DISPLAY_OFF.swap(off, Ordering::SeqCst);
    if previous != off {
        note_hold_edge(off, previous);
        crate::logutil::log(if off {
            "power: display off"
        } else {
            "power: display on"
        });
    }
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
    const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
    const PBT_POWERSETTINGCHANGE: usize = 0x8013;
    const WTS_SESSION_LOCK: usize = 0x7;
    const WTS_SESSION_UNLOCK: usize = 0x8;
    const NOTIFY_FOR_THIS_SESSION: u32 = 0;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const DEVICE_NOTIFY_CALLBACK: u32 = 0x0000_0002;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // GUID_CONSOLE_DISPLAY_STATE. 0 = off, 1 = on, 2 = dimmed.
    const CONSOLE_DISPLAY: Guid = Guid {
        data1: 0x6fe6_9556,
        data2: 0x704a,
        data3: 0x47a0,
        data4: [0x8f, 0x24, 0xc2, 0x8d, 0x93, 0x6f, 0xda, 0x47],
    };
    // GUID_SESSION_DISPLAY_STATUS. Same 0/1/2 values, for the session the
    // recorder is running in (Modern Standby turns this off).
    const SESSION_DISPLAY: Guid = Guid {
        data1: 0x2b84_c20e,
        data2: 0xad23,
        data3: 0x4ddb,
        data4: [0x93, 0xdb, 0x05, 0xff, 0xbd, 0x7e, 0xfc, 0xa5],
    };

    #[repr(C)]
    struct DeviceNotifySubscribeParameters {
        callback: Option<unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> u32>,
        context: *mut c_void,
    }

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
        fn RegisterPowerSettingNotification(recipient: isize, guid: *const Guid, flags: u32)
            -> isize;
    }

    #[link(name = "powrprof")]
    extern "system" {
        fn PowerRegisterSuspendResumeNotification(
            flags: u32,
            recipient: *mut DeviceNotifySubscribeParameters,
            registration: *mut isize,
        ) -> u32;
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
            super::set_locked(true);
        } else if msg == WM_WTSSESSION_CHANGE && wparam == WTS_SESSION_UNLOCK {
            super::set_locked(false);
        } else if msg == WM_POWERBROADCAST && wparam == PBT_APMSUSPEND {
            super::set_sleeping(true);
        } else if msg == WM_POWERBROADCAST
            && (wparam == PBT_APMRESUMESUSPEND || wparam == PBT_APMRESUMEAUTOMATIC)
        {
            super::set_sleeping(false);
        } else if msg == WM_POWERBROADCAST && wparam == PBT_POWERSETTINGCHANGE {
            if let Some(off) = display_off_from_setting(lparam) {
                super::set_display_off(off);
            }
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
        register_modern_standby();
        if unsafe { RegisterPowerSettingNotification(hwnd, &CONSOLE_DISPLAY, 0) } == 0 {
            crate::logutil::log("display watch could not register console display state");
        }
        if unsafe { RegisterPowerSettingNotification(hwnd, &SESSION_DISPLAY, 0) } == 0 {
            crate::logutil::log("display watch could not register session display status");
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

    fn register_modern_standby() {
        let params = Box::leak(Box::new(DeviceNotifySubscribeParameters {
            callback: Some(on_suspend_resume),
            context: std::ptr::null_mut(),
        }));
        let mut registration = 0isize;
        let status = unsafe {
            PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, params, &mut registration)
        };
        if status != 0 {
            crate::logutil::log(&format!(
                "display watch could not register for Modern Standby ({status})"
            ));
        }
    }

    unsafe extern "system" fn on_suspend_resume(
        _context: *mut c_void,
        kind: u32,
        _setting: *mut c_void,
    ) -> u32 {
        if kind == PBT_APMSUSPEND as u32 {
            super::set_sleeping(true);
        } else if kind == PBT_APMRESUMESUSPEND as u32 || kind == PBT_APMRESUMEAUTOMATIC as u32 {
            super::set_sleeping(false);
        }
        0
    }

    fn display_off_from_setting(lparam: isize) -> Option<bool> {
        if lparam == 0 {
            return None;
        }
        unsafe {
            let guid = &*(lparam as *const Guid);
            if !same_guid(guid, &CONSOLE_DISPLAY) && !same_guid(guid, &SESSION_DISPLAY) {
                return None;
            }
            let len_ptr = (lparam as *const u8).add(std::mem::size_of::<Guid>()) as *const u32;
            if std::ptr::read_unaligned(len_ptr) < 4 {
                return None;
            }
            let value = std::ptr::read_unaligned(
                (lparam as *const u8).add(std::mem::size_of::<Guid>() + 4) as *const u32,
            );
            match value {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            }
        }
    }

    fn same_guid(left: &Guid, right: &Guid) -> bool {
        left.data1 == right.data1
            && left.data2 == right.data2
            && left.data3 == right.data3
            && left.data4 == right.data4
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
        let _ = std::thread::Builder::new()
            .name("power-watch".into())
            .spawn(watch_power);
    }

    #[link(name = "System")]
    extern "C" {
        fn notify_register_file_descriptor(
            name: *const i8,
            notify_fd: *mut i32,
            flags: i32,
            out_token: *mut i32,
        ) -> u32;
    }

    fn watch_power() {
        use std::io::Read;
        use std::os::unix::io::FromRawFd;
        let mut fd = -1i32;
        let mut lock_token = 0i32;
        let mut unlock_token = 0i32;
        let mut sleep_token = 0i32;
        let mut wake_token = 0i32;
        let mut registered = 0u32;
        unsafe {
            if notify_register_file_descriptor(
                c"com.apple.screenIsLocked".as_ptr(),
                &mut fd,
                0,
                &mut lock_token,
            ) == 0
            {
                registered += 1;
            }
            if notify_register_file_descriptor(
                c"com.apple.screenIsUnlocked".as_ptr(),
                &mut fd,
                0,
                &mut unlock_token,
            ) == 0
            {
                registered += 1;
            }
            if notify_register_file_descriptor(
                c"com.apple.system.powermanagement.sleep".as_ptr(),
                &mut fd,
                0,
                &mut sleep_token,
            ) == 0
            {
                registered += 1;
            }
            if notify_register_file_descriptor(
                c"com.apple.system.powermanagement.wake".as_ptr(),
                &mut fd,
                0,
                &mut wake_token,
            ) == 0
            {
                registered += 1;
            }
        }
        if registered == 0 || fd < 0 {
            return;
        }
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        let mut buf = [0u8; 4];
        loop {
            if file.read_exact(&mut buf).is_err() {
                break;
            }
            let token = i32::from_ne_bytes(buf);
            if token == lock_token {
                super::set_locked(true);
            } else if token == unlock_token {
                super::set_locked(false);
            } else if token == sleep_token {
                super::set_sleeping(true);
            } else if token == wake_token {
                super::set_sleeping(false);
            }
        }
    }
}
