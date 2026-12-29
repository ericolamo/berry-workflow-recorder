//! Launch at login uses a local registry value or a LaunchAgent file. No network.

use std::path::Path;

const APP_NAME: &str = "Berry Workflow Recorder";
#[cfg(target_os = "macos")]
const LABEL: &str = "com.berryai.workflow-recorder";

pub fn set_enabled(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if recorder_core::is_app_translocated(&exe) {
        return;
    }
    if enabled {
        enable(&exe);
    } else {
        disable();
    }
}

#[cfg(windows)]
fn enable(exe: &Path) {
    let value = format!("\"{}\"", exe.display());
    let _ = recorder_core::command("reg")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            APP_NAME,
            "/t",
            "REG_SZ",
            "/d",
            &value,
            "/f",
        ])
        .status();
}

#[cfg(windows)]
fn disable() {
    let _ = recorder_core::command("reg")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            APP_NAME,
            "/f",
        ])
        .status();
}

/// 1 enabled, 2 needs approval, 0 off, -1 unknown.
pub fn login_status() -> i32 {
    #[cfg(target_os = "macos")]
    {
        let status = crate::mac_capture::login_status();
        if status >= 0 {
            return status;
        }
    }
    -1
}

#[cfg(target_os = "macos")]
fn enable(exe: &Path) {
    let status = crate::mac_capture::login_set(true);
    if status >= 0 {
        remove_legacy_agent();
        return;
    }
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let dir = home.join("Library/LaunchAgents");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{LABEL}.plist"));
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>RunAtLoad</key><true/>
<key>ProgramArguments</key>
<array><string>{}</string></array>
</dict></plist>
"#,
        xml_escape(&exe.display().to_string())
    );
    let _ = std::fs::write(&path, body);
    let _ = recorder_core::command("launchctl")
        .args(["bootstrap", &format!("gui/{}", uid()), &path.display().to_string()])
        .status();
}

#[cfg(target_os = "macos")]
fn uid() -> u32 {
    unsafe { libc_getuid() }
}

#[cfg(target_os = "macos")]
extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

#[cfg(target_os = "macos")]
fn remove_legacy_agent() {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let path = home
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"));
    if !path.exists() {
        return;
    }
    let _ = recorder_core::command("launchctl")
        .args(["bootout", &format!("gui/{}/{}", uid(), LABEL)])
        .status();
    let _ = std::fs::remove_file(path);
}

#[cfg(target_os = "macos")]
fn disable() {
    let _ = crate::mac_capture::login_set(false);
    remove_legacy_agent();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn enable(_exe: &Path) {}

#[cfg(not(any(windows, target_os = "macos")))]
fn disable() {}

#[cfg(target_os = "macos")]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
