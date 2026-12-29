#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const SCREEN_RECORDING_HELP: &str = "\
macOS has not allowed screen recording yet.

1. Open System Settings → Privacy & Security → Screen Recording.
2. Turn on Berry Workflow Recorder. If the switch is already on, turn it off and on again.
3. Quit this app from its menu and open it again.
4. Press Start.

Until that permission is on, nothing is recorded. The icon stays neutral.";

pub fn screen_recording_allowed() -> bool {
    #[cfg(target_os = "macos")]
    {
        preflight()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn ensure_screen_recording() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if preflight() {
            return Ok(());
        }
        let _ = request();
        if preflight() {
            return Ok(());
        }
        return Err(crate::i18n::t("dialog.permission.body"));
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(())
    }
}

/// Open the Screen Recording list in System Settings. The prompt itself only
/// appears the first time; after that the user has to turn the switch on.
pub fn open_screen_recording_settings() {
    #[cfg(target_os = "macos")]
    {
        let modern = crate::mac_capture::macos_major() >= 13;
        let url = if modern {
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_ScreenCapture"
        } else {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        };
        let opened = recorder_core::command("open").arg(url).status();
        if modern && opened.map(|status| !status.success()).unwrap_or(true) {
            let _ = recorder_core::command("open")
                .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
                .status();
        }
    }
}

/// After an update the ad-hoc signature changes, so macOS may keep a stale
/// Screen Recording entry and refuse capture until the user removes it.
pub fn permission_body_after_update() -> String {
    crate::i18n::t("dialog.permission.stale")
}

#[cfg(target_os = "macos")]
fn preflight() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

#[cfg(target_os = "macos")]
fn request() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}
