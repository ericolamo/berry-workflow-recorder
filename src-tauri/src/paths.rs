//! Local folders. Desktop, Videos, and Documents come from the OS known-folder
//! list so a OneDrive-redirected Desktop is the real Desktop, not the old path.

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Berry Workflow Recorder")
}

pub fn sessions_dir() -> PathBuf {
    data_dir().join("sessions")
}

pub fn log_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            return home
                .join("Library/Logs/Berry Workflow Recorder")
                .join("recorder.log");
        }
    }
    data_dir().join("recorder.log")
}

/// Default folder for a new Mac install. An existing save-folder setting is kept.
pub fn mac_movies_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Movies")
        .join("Berry Workflow Recorder")
}

pub fn state_path() -> PathBuf {
    data_dir().join("state.json")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// The user's Desktop, including a Desktop that OneDrive has taken over.
pub fn desktop_dir() -> PathBuf {
    known_folder(Known::Desktop)
        .or_else(dirs::desktop_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
}

pub fn videos_dir() -> Option<PathBuf> {
    known_folder(Known::Videos).or_else(dirs::video_dir)
}

pub fn documents_dir() -> Option<PathBuf> {
    known_folder(Known::Documents).or_else(dirs::document_dir)
}

enum Known {
    Desktop,
    Videos,
    Documents,
}

fn known_folder(which: Known) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_known_folder(which)
    }
    #[cfg(not(windows))]
    {
        let _ = which;
        None
    }
}

#[cfg(windows)]
fn windows_known_folder(which: Known) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // FOLDERID_Desktop, FOLDERID_Videos, FOLDERID_Documents.
    // Flags 0 asks for the current location, so Known Folder Move (OneDrive)
    // returns the redirected folder instead of the original empty one.
    const DESKTOP: Guid = Guid {
        data1: 0xB4BF_CC3A,
        data2: 0xDB2C,
        data3: 0x424C,
        data4: [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
    };
    const VIDEOS: Guid = Guid {
        data1: 0x1898_9B1D,
        data2: 0x99B5,
        data3: 0x455B,
        data4: [0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC],
    };
    const DOCUMENTS: Guid = Guid {
        data1: 0xFDD3_9AD0,
        data2: 0x238F,
        data3: 0x46AF,
        data4: [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7],
    };

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut core::ffi::c_void, model: u32) -> i32;
        fn CoTaskMemFree(ptr: *mut core::ffi::c_void);
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: *mut core::ffi::c_void,
            path: *mut *mut u16,
        ) -> i32;
    }

    std::thread_local! {
        static COM_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    COM_READY.with(|ready| {
        if ready.get() {
            return;
        }
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        // 0x80010106 is RPC_E_CHANGED_MODE: this thread already has COM.
        if hr >= 0 || hr == 0x8001_0106u32 as i32 {
            ready.set(true);
        }
    });

    let id = match which {
        Known::Desktop => &DESKTOP,
        Known::Videos => &VIDEOS,
        Known::Documents => &DOCUMENTS,
    };
    let mut raw = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) };
    if hr < 0 || raw.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *raw.add(len) != 0 {
            len += 1;
        }
    }
    let text = {
        let slice = unsafe { std::slice::from_raw_parts(raw, len) };
        OsString::from_wide(slice)
    };
    unsafe { CoTaskMemFree(raw.cast()) };
    let path = PathBuf::from(text);
    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path)
    }
}
