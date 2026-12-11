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

#[cfg(target_os = "macos")]
fn enable(exe: &Path) {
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
    let _ = std::fs::write(path, body);
}

#[cfg(target_os = "macos")]
fn disable() {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let path = home
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"));
    let _ = std::fs::remove_file(path);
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
