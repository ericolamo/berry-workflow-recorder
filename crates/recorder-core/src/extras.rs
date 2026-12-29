//! Decisions added for the v0.4 audit: disk, cloud folders, recovery notices,
//! encoder flush, power hold, pace, tray icon, borders, and long paths.

use std::path::Path;
use std::time::{Duration, Instant};

pub fn bytes_needed_to_finish(segment_bytes: u64) -> u64 {
    segment_bytes.saturating_add(segment_bytes / 10)
}

/// A pad or re-encode writes a second copy beside the originals.
pub fn bytes_needed_to_reencode(segment_bytes: u64) -> u64 {
    segment_bytes.saturating_mul(2)
}

pub fn cloud_sync_hint(path: &Path) -> Option<&'static str> {
    let flat = path.to_string_lossy();
    if flat.contains("iCloud Drive") {
        return Some("iCloud Drive");
    }
    if flat.contains("Google Drive") || flat.contains("GoogleDrive") || flat.contains("My Drive") {
        return Some("Google Drive");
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
        if text.eq_ignore_ascii_case("Google Drive")
            || text.eq_ignore_ascii_case("GoogleDrive")
            || text.eq_ignore_ascii_case("My Drive")
        {
            return Some("Google Drive");
        }
        if text.eq_ignore_ascii_case("Mobile Documents") || text.contains("com~apple~CloudDocs") {
            return Some("iCloud");
        }
    }
    None
}

/// macOS Desktop & Documents in iCloud keeps `~/Desktop` as the path and
/// mirrors it under the ubiquity container.
pub fn icloud_desktop_and_documents(home: &Path) -> bool {
    let root = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    root.join("Desktop").is_dir() || root.join("Documents").is_dir()
}

pub fn is_app_translocated(path: &Path) -> bool {
    path.to_string_lossy().contains("AppTranslocation")
}

/// True when a Mac app is not running from /Applications or ~/Applications.
/// Disk images, Downloads, the Desktop, and App Translocation all count.
pub fn mac_app_needs_applications(path: &Path) -> bool {
    let text = path.to_string_lossy();
    !(text.contains("/Applications/") || text.starts_with("/Applications/"))
}

/// Kill a recorded pid only when it is still this app's sidecar and the
/// process start time is the one we wrote down. A reused pid fails this.
pub fn may_terminate_recorded(
    image_is_sidecar: bool,
    recorded_start_ms: u64,
    live_start_ms: u64,
) -> bool {
    if !image_is_sidecar || recorded_start_ms == 0 || live_start_ms == 0 {
        return false;
    }
    recorded_start_ms.abs_diff(live_start_ms) <= 5_000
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

/// Failed saves stay in place and are retried. Renaming them out of the
/// retry list hid recordings after the third launch.
pub fn should_quarantine(_attempts: u32) -> bool {
    false
}

pub fn counts_as_save_failure(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    !(lower.contains("disk") || lower.contains("space") || lower.contains("not enough"))
}

/// Keep waiting while the file is growing, and through a quiet stretch.
/// One poll that does not grow is not a reason to kill the encoder.
/// `quiet_for` is how long the size has stayed the same. Give up after 3 minutes total.
pub fn keep_waiting_for_encoder(
    previous: u64,
    current: u64,
    elapsed: Duration,
    quiet_for: Duration,
) -> bool {
    if elapsed >= Duration::from_secs(3 * 60) {
        return false;
    }
    if current > previous {
        return true;
    }
    quiet_for < Duration::from_secs(20)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Lock,
    Unlock,
    Suspend,
    Resume,
    /// The console or session display turned off (Modern Standby does this
    /// without a classic suspend message).
    DisplayOff,
    DisplayOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldState {
    Running,
    UserPaused,
    SystemHeld,
}

/// Lock, sleep, and display-off are separate. Clearing one does not clear
/// the others. Any of them keeps capture paused.
///
/// Modern Standby (connected standby) often never delivers classic
/// `PBT_APMSUSPEND`. The panel still turns off, capture handles go invalid,
/// and a broken encoder on wake must not be treated as "the user pressed Stop".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerFlags {
    pub locked: bool,
    pub sleeping: bool,
    pub display_off: bool,
}

/// What the operating system says right now. `Unknown` means this process
/// cannot see lock or sleep, so an explicit Resume may clear a stale hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsPower {
    Unknown,
    Known(PowerFlags),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeChoice {
    /// Start capturing again. `power` is the hold to keep (cleared when stale).
    Resume { power: PowerFlags },
    StayPaused { power: PowerFlags, disk: bool },
}

/// Disk space coming back must not start capture while the screen is locked
/// or the machine is asleep. Only an explicit Resume consults this.
pub fn explicit_resume(
    stored: PowerFlags,
    observed: OsPower,
    disk_held: bool,
    disk_low: bool,
) -> ResumeChoice {
    let power = match observed {
        OsPower::Known(live) => live,
        OsPower::Unknown => PowerFlags::default(),
    };
    let _ = stored;
    if power.held() {
        return ResumeChoice::StayPaused { power, disk: false };
    }
    if disk_held && disk_low {
        return ResumeChoice::StayPaused {
            power,
            disk: true,
        };
    }
    ResumeChoice::Resume { power }
}

/// A background check, such as disk space returning, never clears a lock.
pub fn automatic_resume(power: PowerFlags, disk_held: bool, disk_low: bool) -> bool {
    !power.held() && !(disk_held && disk_low)
}

/// The first quit joins. A second request leaves the pieces for the next launch.
pub fn quit_should_join(exit_requests: u32) -> bool {
    exit_requests < 2
}

impl PowerFlags {
    pub fn held(self) -> bool {
        self.locked || self.sleeping || self.display_off
    }

    pub fn apply(mut self, event: PowerEvent) -> Self {
        match event {
            PowerEvent::Lock => self.locked = true,
            PowerEvent::Unlock => self.locked = false,
            PowerEvent::Suspend => self.sleeping = true,
            PowerEvent::Resume => self.sleeping = false,
            PowerEvent::DisplayOff => self.display_off = true,
            PowerEvent::DisplayOn => self.display_off = false,
        }
        self
    }
}

/// Short label for the log, so a later report can tell lock from sleep from
/// the panel turning off.
pub fn hold_reason(flags: PowerFlags) -> String {
    let mut parts = Vec::new();
    if flags.locked {
        parts.push("lock");
    }
    if flags.sleeping {
        parts.push("sleep");
    }
    if flags.display_off {
        parts.push("display off");
    }
    if parts.is_empty() {
        "clear".to_string()
    } else {
        parts.join(", ")
    }
}

/// A dead encoder publishes the recording only when capture was actually
/// running. Standby, a locked session, invalid display handles, or a long
/// freeze (the monotonic clock jumps across Modern Standby) keep the same
/// session open.
pub fn encoder_fault_ends_session(
    power_held: bool,
    captures_failing: bool,
    woke_from_gap: bool,
) -> bool {
    !(power_held || captures_failing || woke_from_gap)
}

/// True when the time since the last stored frame is too long to be a slow
/// frame. Modern Standby freezes the process; on wake the clock has jumped.
/// Longer than this between two samples means the machine was frozen (sleep,
/// Modern Standby), not that the user was recording. The slice is dropped.
/// Shorter stalls, including a slow segment finalize, still count.
pub const RECORDED_GAP: Duration = Duration::from_secs(30);

/// How much of `now - since` is recorded time.
///
/// A backwards step (the monotonic clock jumped on wake) contributes nothing.
/// A jump longer than [`RECORDED_GAP`] is standby, not recorded time. Callers
/// must sample often and keep the total in a plain `Duration`, so one bad
/// sample cannot wipe the session.
pub fn recorded_slice(since: Instant, now: Instant, max_gap: Duration) -> Duration {
    if now < since {
        return Duration::ZERO;
    }
    let delta = now.saturating_duration_since(since);
    if delta > max_gap {
        Duration::ZERO
    } else {
        delta
    }
}

/// Recorded time for one session. Pauses freeze it. Segment breaks, a new
/// encoder, and a resume after standby keep the same bank.
#[derive(Clone, Debug)]
pub struct RecordedClock {
    banked: Duration,
    running_since: Option<Instant>,
}

impl RecordedClock {
    pub fn new() -> Self {
        Self {
            banked: Duration::ZERO,
            running_since: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running_since.is_some()
    }

    pub fn banked(&self) -> Duration {
        self.banked
    }

    pub fn running_since(&self) -> Option<Instant> {
        self.running_since
    }

    /// Add the sane slice since the last sample and keep running from `now`.
    pub fn bank(&mut self, now: Instant) {
        if let Some(since) = self.running_since {
            self.banked = self
                .banked
                .saturating_add(recorded_slice(since, now, RECORDED_GAP));
            self.running_since = Some(now);
        }
    }

    pub fn pause(&mut self, now: Instant) {
        self.bank(now);
        self.running_since = None;
    }

    pub fn resume(&mut self, now: Instant) {
        if self.running_since.is_none() {
            self.running_since = Some(now);
        }
    }

    pub fn read(&self, now: Instant) -> Duration {
        self.banked.saturating_add(
            self.running_since
                .map(|since| recorded_slice(since, now, RECORDED_GAP))
                .unwrap_or_default(),
        )
    }
}

impl Default for RecordedClock {
    fn default() -> Self {
        Self::new()
    }
}

pub fn woke_from_long_gap(since_last_frame: Duration, frame_interval: Duration) -> bool {
    let from_pace = frame_interval.saturating_mul(8);
    let limit = if from_pace > Duration::from_secs(45) {
        from_pace
    } else {
        Duration::from_secs(45)
    };
    since_last_frame > limit
}

pub fn apply_power(state: HoldState, event: PowerEvent) -> HoldState {
    match (state, event) {
        (HoldState::UserPaused, _) => HoldState::UserPaused,
        (_, PowerEvent::Lock | PowerEvent::Suspend | PowerEvent::DisplayOff) => {
            HoldState::SystemHeld
        }
        (
            HoldState::SystemHeld,
            PowerEvent::Unlock | PowerEvent::Resume | PowerEvent::DisplayOn,
        ) => HoldState::Running,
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
pub fn scrap_is_old(age_secs: u64) -> bool {
    age_secs >= 14 * 24 * 60 * 60
}

/// macOS origins are already points. Windows origins are physical pixels and
/// become DIPs by this monitor's own scale.
pub fn border_frame(
    already_points: bool,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    pixel_w: u32,
    pixel_h: u32,
) -> (i32, i32, u32, u32) {
    if already_points || pixel_w == 0 || pixel_h == 0 || width == 0 || height == 0 {
        return (x, y, width.max(1), height.max(1));
    }
    (
        border_dip(x, pixel_w, width),
        border_dip(y, pixel_h, height),
        border_dip(width as i32, pixel_w, width).max(1) as u32,
        border_dip(height as i32, pixel_h, height).max(1) as u32,
    )
}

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
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    let start = body
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(body.len());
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
        assert_eq!(bytes_needed_to_reencode(1_000), 2_000);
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
        assert_eq!(
            cloud_sync_hint(Path::new(r"C:\Users\ada\Google Drive\Desktop")),
            Some("Google Drive")
        );
        assert_eq!(
            cloud_sync_hint(Path::new("/Users/ada/My Drive/Desktop")),
            Some("Google Drive")
        );
        let (x, y, w, h) = border_frame(true, 100, 200, 1440, 900, 2880, 1800);
        assert_eq!((x, y, w, h), (100, 200, 1440, 900));
        let (x, y, w, h) = border_frame(false, 200, 100, 1440, 900, 2880, 1800);
        assert_eq!((x, y, w, h), (100, 50, 720, 450));
        assert!(!scrap_is_old(13 * 24 * 60 * 60));
        assert!(scrap_is_old(14 * 24 * 60 * 60));
        assert_eq!(cloud_sync_hint(Path::new("/Users/ada/Desktop")), None);
        assert_eq!(
            cloud_sync_hint(Path::new(
                "/Users/ada/Library/Mobile Documents/com~apple~CloudDocs/Desktop"
            )),
            Some("iCloud")
        );
        assert!(is_app_translocated(Path::new(
            "/private/var/folders/x/AppTranslocation/ABC/d/Berry Workflow Recorder.app"
        )));
        assert!(!is_app_translocated(Path::new(
            "/Applications/Berry Workflow Recorder.app"
        )));
        assert!(mac_app_needs_applications(Path::new(
            "/Volumes/Berry Workflow Recorder/Berry Workflow Recorder.app"
        )));
        assert!(mac_app_needs_applications(Path::new(
            "/Users/ada/Downloads/Berry Workflow Recorder.app"
        )));
        assert!(mac_app_needs_applications(Path::new(
            "/private/var/folders/x/AppTranslocation/ABC/d/Berry Workflow Recorder.app"
        )));
        assert!(!mac_app_needs_applications(Path::new(
            "/Applications/Berry Workflow Recorder.app"
        )));
        assert!(!mac_app_needs_applications(Path::new(
            "/Users/ada/Applications/Berry Workflow Recorder.app"
        )));
        assert!(mac_app_needs_applications(Path::new(
            "/Users/ada/Desktop/Berry Workflow Recorder.app"
        )));
        assert!(may_terminate_recorded(true, 1_000, 1_500));
        assert!(!may_terminate_recorded(true, 1_000, 20_000));
        assert!(!may_terminate_recorded(false, 1_000, 1_000));
        assert!(!may_terminate_recorded(true, 0, 1_000));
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
        assert!(!should_quarantine(3));
        assert!(!counts_as_save_failure("not enough disk space"));
        assert!(counts_as_save_failure("could not join the segments"));
    }

    #[test]
    fn flush_waits_while_the_file_grows() {
        assert!(keep_waiting_for_encoder(
            10,
            20,
            Duration::from_secs(1),
            Duration::from_secs(0)
        ));
        assert!(keep_waiting_for_encoder(
            20,
            20,
            Duration::from_secs(1),
            Duration::from_secs(1)
        ));
        assert!(!keep_waiting_for_encoder(
            20,
            20,
            Duration::from_secs(30),
            Duration::from_secs(20)
        ));
        assert!(!keep_waiting_for_encoder(
            10,
            40,
            Duration::from_secs(180),
            Duration::from_secs(0)
        ));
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
        let locked = PowerFlags::default().apply(PowerEvent::Lock);
        assert!(locked.held());
        let still_locked = locked.apply(PowerEvent::Resume);
        assert!(still_locked.locked && !still_locked.sleeping && still_locked.held());
        let asleep = PowerFlags::default().apply(PowerEvent::Suspend);
        let still_asleep = asleep.apply(PowerEvent::Unlock);
        assert!(still_asleep.sleeping && !still_asleep.locked);
        assert!(!still_locked.apply(PowerEvent::Unlock).held());
        assert!(!still_asleep.apply(PowerEvent::Resume).held());
        let locked = PowerFlags {
            locked: true,
            sleeping: false,
            display_off: false,
        };
        let display_off = PowerFlags::default().apply(PowerEvent::DisplayOff);
        assert!(display_off.display_off && display_off.held() && !display_off.sleeping);
        assert!(matches!(
            explicit_resume(display_off, OsPower::Known(display_off), false, false),
            ResumeChoice::StayPaused { disk: false, .. }
        ));
        assert!(matches!(
            explicit_resume(
                display_off,
                OsPower::Known(PowerFlags::default()),
                false,
                false
            ),
            ResumeChoice::Resume { .. }
        ));
        assert!(!encoder_fault_ends_session(true, false, false));
        assert!(!encoder_fault_ends_session(false, true, false));
        assert!(!encoder_fault_ends_session(false, false, true));
        assert!(encoder_fault_ends_session(false, false, false));
        assert!(!woke_from_long_gap(
            Duration::from_secs(30),
            Duration::from_secs(1)
        ));
        assert!(woke_from_long_gap(
            Duration::from_secs(90),
            Duration::from_secs(1)
        ));
        assert_eq!(hold_reason(display_off), "display off");
        let t0 = Instant::now();
        let mut clock = RecordedClock::new();
        clock.resume(t0);
        clock.bank(t0 + Duration::from_secs(1));
        clock.bank(t0 + Duration::from_secs(2));
        assert_eq!(clock.banked(), Duration::from_secs(2));
        // A backwards monotonic step must not wipe what was already banked.
        clock.bank(t0);
        assert_eq!(clock.banked(), Duration::from_secs(2));
        assert_eq!(
            clock.read(t0 + Duration::from_millis(400)),
            Duration::from_secs(2) + Duration::from_millis(400)
        );
        // Samples every second through 90s, then a 3-hour standby jump.
        let mut slept = RecordedClock::new();
        slept.resume(t0);
        let mut cursor = t0;
        for _ in 0..90 {
            cursor += Duration::from_secs(1);
            slept.bank(cursor);
        }
        assert_eq!(slept.banked(), Duration::from_secs(90));
        slept.bank(cursor + Duration::from_secs(3 * 3600));
        assert_eq!(slept.banked(), Duration::from_secs(90));
        slept.bank(cursor + Duration::from_secs(3 * 3600 + 1));
        assert_eq!(slept.banked(), Duration::from_secs(91));
        // Pause freezes the total. Resume after a segment break keeps adding.
        let mut session = RecordedClock::new();
        session.resume(t0);
        let mut cursor = t0;
        for _ in 0..(12 * 60) {
            cursor += Duration::from_secs(1);
            session.bank(cursor);
        }
        session.pause(cursor);
        assert_eq!(
            session.read(cursor + Duration::from_secs(600)),
            Duration::from_secs(12 * 60)
        );
        session.resume(cursor + Duration::from_secs(600));
        session.bank(cursor + Duration::from_secs(630));
        assert_eq!(session.banked(), Duration::from_secs(12 * 60 + 30));
        assert_eq!(
            hold_reason(PowerFlags {
                locked: true,
                sleeping: true,
                display_off: true,
            }),
            "lock, sleep, display off"
        );
        assert!(matches!(
            explicit_resume(locked, OsPower::Known(locked), true, false),
            ResumeChoice::StayPaused { disk: false, .. }
        ));
        assert!(!automatic_resume(locked, true, false));
        assert!(matches!(
            explicit_resume(locked, OsPower::Known(PowerFlags::default()), true, false),
            ResumeChoice::Resume { .. }
        ));
        assert!(matches!(
            explicit_resume(locked, OsPower::Unknown, false, false),
            ResumeChoice::Resume { .. }
        ));
        assert!(matches!(
            explicit_resume(PowerFlags::default(), OsPower::Unknown, true, true),
            ResumeChoice::StayPaused { disk: true, .. }
        ));
        assert!(quit_should_join(1));
        assert!(!quit_should_join(2));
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
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(br#"{"version":"0.5"}"#);
        assert!(manifest_body_ok(&bom));
    }
}
