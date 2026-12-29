//! ScreenCaptureKit stills for macOS 12.3 and later.
//! A missing or empty image is an error. The caller leaves that region black
//! and does not treat a null image as a successful frame.

#[cfg(target_os = "macos")]
mod ffi {
    extern "C" {
        pub fn bwr_capture_display(
            display_id: u32,
            out: *mut *mut u8,
            width: *mut u32,
            height: *mut u32,
        ) -> i32;
        pub fn bwr_free(ptr: *mut u8);
        pub fn bwr_activity_begin() -> *mut std::ffi::c_void;
        pub fn bwr_activity_end(token: *mut std::ffi::c_void);
        pub fn bwr_macos_major() -> i32;
        pub fn bwr_login_status() -> i32;
        pub fn bwr_login_set(enabled: i32) -> i32;
        pub fn bwr_watch_power_off(callback: extern "C" fn());
        pub fn bwr_reply_terminate();
        pub fn bwr_refresh_displays();
    }
}

#[cfg(target_os = "macos")]
pub fn capture(display_id: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let mut ptr = std::ptr::null_mut();
    let mut width = 0u32;
    let mut height = 0u32;
    let rc = unsafe { ffi::bwr_capture_display(display_id, &mut ptr, &mut width, &mut height) };
    if rc != 0 || ptr.is_null() || width == 0 || height == 0 {
        if !ptr.is_null() {
            unsafe { ffi::bwr_free(ptr) };
        }
        return Err("screen capture returned no image".into());
    }
    let len = width as usize * height as usize * 4;
    let rgba = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    unsafe { ffi::bwr_free(ptr) };
    Ok((width, height, rgba))
}

#[cfg(target_os = "macos")]
pub fn activity_begin() -> *mut std::ffi::c_void {
    unsafe { ffi::bwr_activity_begin() }
}

#[cfg(target_os = "macos")]
pub fn activity_end(token: *mut std::ffi::c_void) {
    unsafe { ffi::bwr_activity_end(token) }
}

#[cfg(target_os = "macos")]
pub fn macos_major() -> i32 {
    unsafe { ffi::bwr_macos_major() }
}

#[cfg(target_os = "macos")]
pub fn login_status() -> i32 {
    unsafe { ffi::bwr_login_status() }
}

#[cfg(target_os = "macos")]
pub fn login_set(enabled: bool) -> i32 {
    unsafe { ffi::bwr_login_set(if enabled { 1 } else { 0 }) }
}

#[cfg(target_os = "macos")]
pub fn watch_power_off(callback: extern "C" fn()) {
    unsafe { ffi::bwr_watch_power_off(callback) }
}

#[cfg(target_os = "macos")]
pub fn reply_terminate() {
    unsafe { ffi::bwr_reply_terminate() }
}

#[cfg(target_os = "macos")]
pub fn refresh_displays() {
    unsafe { ffi::bwr_refresh_displays() }
}
