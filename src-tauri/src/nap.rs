//! Keep macOS from napping the recorder while a session is capturing.
//! System sleep is still allowed, so closing the lid can pause the recording.

use std::sync::Mutex;

static TOKEN: Mutex<usize> = Mutex::new(0);

pub fn set_recording(recording: bool) {
    #[cfg(target_os = "macos")]
    {
        let mut token = TOKEN.lock().unwrap_or_else(|poison| poison.into_inner());
        if recording && *token == 0 {
            *token = crate::mac_capture::activity_begin() as usize;
        } else if !recording && *token != 0 {
            crate::mac_capture::activity_end(*token as *mut std::ffi::c_void);
            *token = 0;
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = recording;
    }
}
