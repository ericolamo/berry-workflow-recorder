//! Decisions added for the v0.4 audit: disk, cloud folders, recovery notices,
//! encoder flush, power hold, pace, tray icon, borders, and long paths.

use std::path::Path;
use std::time::Duration;

pub fn bytes_needed_to_finish(segment_bytes: u64) -> u64 {
    segment_bytes.saturating_add(segment_bytes / 10)
}

pub fn cloud_sync_hint(path: &Path) -> Option<&'static str> {
    let flat = path.to_string_lossy();
    if flat.contains("iCloud Drive") {
        return Some("iCloud Drive");
    }
    for component in path.components() {
        let text = component.as_os_str().to_string_lossy();
        if text.eq_ignore_ascii_case("OneDrive") || text.contains("OneDrive") {
            return Some("OneDrive");
        }
        if text.eq_ignore_ascii_case("CloudStorage") {
            return Some("CloudStorage");
        }
        if text.eq_ignore_ascii_case("Dropbox") {
            return Some("Dropbox");
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    pub saved: Vec<String>,
    pub leftover: Vec<String>,
}

pub fn merge_notices(saved: &[String], leftover: &[String]) -> RecoveryReport {
    RecoveryReport {
        saved: saved.to_vec(),
        leftover: leftover.to_vec(),
    }
}

pub fn should_quarantine(attempts: u32) -> bool {
    attempts >= 3
}

/// Keep waiting while the segment file is still growing. Give up after 3 minutes.
pub fn keep_waiting_for_encoder(previous: u64, current: u64, elapsed: Duration) -> bool {
    if elapsed >= Duration::from_secs(3 * 60) {
        return false;
    }
    current > previous
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Lock,
    Unlock,
    Suspend,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldState {
    Running,
    UserPaused,
    SystemHeld,
}

pub fn apply_power(state: HoldState, event: PowerEvent) -> HoldState {
    match (state, event) {
        (HoldState::UserPaused, _) => HoldState::UserPaused,
        (_, PowerEvent::Lock | PowerEvent::Suspend) => HoldState::SystemHeld,
        (HoldState::SystemHeld, PowerEvent::Unlock | PowerEvent::Resume) => HoldState::Running,
        (other, _) => other,
    }
}

pub fn stable_long_enough(elapsed: Duration) -> bool {
    elapsed >= Duration::from_secs(2)
}

pub fn pace_is_behind(frames: u32, elapsed_secs: f64, target_fps: f64) -> bool {
    if elapsed_secs <= 0.0 || target_fps <= 0.0 {
        return false;
    }
    (f64::from(frames) / elapsed_secs) < target_fps * 0.8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIcon {
    Idle,
    Recording,
    Paused,
}

pub fn tray_icon(phase: &str) -> TrayIcon {
    match phase {
        "recording" | "saving" => TrayIcon::Recording,
        "paused" => TrayIcon::Paused,
        _ => TrayIcon::Idle,
    }
}

/// Physical capture pixels to the DIP coordinates a window expects.
pub fn border_dip(physical: i32, pixel: u32, logical: u32) -> i32 {
    if pixel == 0 || logical == 0 || pixel == logical {
        return physical;
    }
    ((i64::from(physical) * i64::from(logical)) / i64::from(pixel)) as i32
}

pub const BORDER_SLOT_COUNT: usize = 16;

pub fn prefix_long_path(text: &str) -> String {
    if text.len() >= 240 && !text.starts_with(r"\\?\") && text.as_bytes().get(1) == Some(&b':') {
        format!(r"\\?\{text}")
    } else {
        text.to_string()
    }
}

pub fn manifest_body_ok(body: &[u8]) -> bool {
    if body.len() > 64 * 1024 {
        return false;
    }
    let trim = trim_ascii(body);
    trim.starts_with(b"{")
}

fn trim_ascii(body: &[u8]) -> &[u8] {
    let start = body.iter().position(|byte| !byte.is_ascii_whitespace()).unwrap_or(body.len());
    &body[start..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn finish_reserves_ten_percent() {
        assert_eq!(bytes_needed_to_finish(1_000), 1_100);
        assert_eq!(bytes_needed_to_finish(0), 0);
    }

    #[test]
    fn cloud_folders_are_named() {
        assert_eq!(
            cloud_sync_hint(Path::new(r"C:\Users\ada\OneDrive\Desktop")),
            Some("OneDrive")
        );
        assert_eq!(
            cloud_sync_hint(Path::new("/Users/ada/Library/CloudStorage/iCloud Drive/Desktop")),
            Some("iCloud Drive")
        );
        assert_eq!(
            cloud_sync_hint(Path::new("/Users/ada/Dropbox/Desktop")),
            Some("Dropbox")
        );
        assert_eq!(cloud_sync_hint(Path::new("/Users/ada/Desktop")), None);
    }

    #[test]
    fn notices_keep_every_path_and_quarantine_starts_at_three() {
        let report = merge_notices(
            &["/desk/a.mp4".into(), "/desk/b.mp4".into()],
            &["/sessions/bad".into()],
        );
        assert_eq!(report.saved.len(), 2);
        assert_eq!(report.leftover, vec!["/sessions/bad".to_string()]);
        assert!(!should_quarantine(2));
        assert!(should_quarantine(3));
    }

    #[test]
    fn flush_waits_while_the_file_grows() {
        assert!(keep_waiting_for_encoder(10, 20, Duration::from_secs(1)));
        assert!(!keep_waiting_for_encoder(20, 20, Duration::from_secs(1)));
        assert!(!keep_waiting_for_encoder(10, 40, Duration::from_secs(180)));
    }

    #[test]
    fn lock_holds_and_unlock_clears() {
        assert_eq!(
            apply_power(HoldState::Running, PowerEvent::Lock),
            HoldState::SystemHeld
        );
        assert_eq!(
            apply_power(HoldState::SystemHeld, PowerEvent::Unlock),
            HoldState::Running
        );
        assert_eq!(
            apply_power(HoldState::UserPaused, PowerEvent::Unlock),
            HoldState::UserPaused
        );
        assert!(!stable_long_enough(Duration::from_millis(1999)));
        assert!(stable_long_enough(Duration::from_secs(2)));
    }

    #[test]
    fn pace_flags_a_short_gap() {
        assert!(pace_is_behind(2, 10.0, 1.0));
        assert!(!pace_is_behind(10, 10.0, 1.0));
    }

    #[test]
    fn tray_icon_follows_the_phase() {
        assert_eq!(tray_icon("idle"), TrayIcon::Idle);
        assert_eq!(tray_icon("recording"), TrayIcon::Recording);
        assert_eq!(tray_icon("paused"), TrayIcon::Paused);
    }

    #[test]
    fn long_windows_paths_get_the_prefix() {
        let long = format!(r"C:\{}", "a".repeat(240));
        assert!(prefix_long_path(&long).starts_with(r"\\?\"));
        assert_eq!(prefix_long_path(r"C:\short"), r"C:\short");
        assert_eq!(border_dip(150, 150, 100), 100);
    }

    #[test]
    fn update_body_must_be_small_json() {
        assert!(!manifest_body_ok(b"<html>no</html>"));
        assert!(!manifest_body_ok(&vec![b'{'; 100 * 1024]));
        assert!(manifest_body_ok(br#"{"version":"0.4"}"#));
    }
}
