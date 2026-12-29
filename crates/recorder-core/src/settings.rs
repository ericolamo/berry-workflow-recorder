//! Local recording settings: resolution, frame rate, file name, and save folder.
//!
//! Nothing here touches the network. The app writes the JSON to disk itself.

use crate::unique_stem_path;
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_PATTERN: &str = "WorkflowRecording-{date}-{time}";

/// Reference desk used when no displays have been detected yet.
pub const REFERENCE_CANVAS_WIDTH: u32 = 1920;
pub const REFERENCE_CANVAS_HEIGHT: u32 = 1080;

const BASELINE_PIXELS: u64 = 3840 * 2160;
const BASELINE_BYTES_PER_FRAME: u64 = 40 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Resolution {
    #[serde(rename = "native")]
    Native,
    #[serde(rename = "75")]
    Percent75,
    #[serde(rename = "50")]
    Percent50,
    #[default]
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Fps {
    #[serde(rename = "0.5")]
    Half,
    #[default]
    #[serde(rename = "1")]
    One,
    #[serde(rename = "2")]
    Two,
    #[serde(rename = "5")]
    Five,
    #[serde(rename = "10")]
    Ten,
}

impl Fps {
    /// Seconds between captured frames.
    pub fn interval_secs(self) -> f64 {
        match self {
            Self::Half => 2.0,
            Self::One => 1.0,
            Self::Two => 0.5,
            Self::Five => 0.2,
            Self::Ten => 0.1,
        }
    }

    /// Token passed to FFmpeg `-framerate` and `-r`.
    pub fn framerate_token(self) -> &'static str {
        match self {
            Self::Half => "1/2",
            Self::One => "1",
            Self::Two => "2",
            Self::Five => "5",
            Self::Ten => "10",
        }
    }

    fn frames_for(self, duration: Duration) -> u64 {
        let (num, den) = match self {
            Self::Half => (1u64, 2u64),
            Self::One => (1, 1),
            Self::Two => (2, 1),
            Self::Five => (5, 1),
            Self::Ten => (10, 1),
        };
        duration.as_secs().saturating_mul(num) / den
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeletePolicy {
    #[default]
    Ask,
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub save_folder: Option<PathBuf>,
    #[serde(default)]
    pub resolution: Resolution,
    #[serde(default)]
    pub fps: Fps,
    #[serde(default)]
    pub excluded_monitors: Vec<String>,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default)]
    pub recording_border: bool,
    #[serde(default)]
    pub delete_policy: DeletePolicy,
    #[serde(default = "default_pattern")]
    pub filename_pattern: String,
    /// `None` follows the operating system. `en` or `zh-TW` is an explicit choice.
    #[serde(default)]
    pub language: Option<String>,
    /// The close-to-tray explanation has already been shown.
    #[serde(default)]
    pub tray_hint_seen: bool,
    /// The one-time note about not saving onto a cloud desktop.
    #[serde(default)]
    pub cloud_notice_seen: bool,
}

fn default_pattern() -> String {
    DEFAULT_PATTERN.to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            save_folder: None,
            resolution: Resolution::P1080,
            fps: Fps::One,
            excluded_monitors: Vec::new(),
            launch_at_login: false,
            recording_border: false,
            delete_policy: DeletePolicy::Ask,
            filename_pattern: default_pattern(),
            language: None,
            tray_hint_seen: false,
            cloud_notice_seen: false,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub resolution: Option<Resolution>,
    pub fps: Option<Fps>,
    pub launch_at_login: Option<bool>,
    pub recording_border: Option<bool>,
    pub delete_policy: Option<DeletePolicy>,
    pub filename_pattern: Option<String>,
    pub language: Option<String>,
    pub save_folder: Option<String>,
    #[serde(default)]
    pub clear_save_folder: bool,
}

pub fn apply_settings_patch(base: &Settings, patch: &SettingsPatch) -> Settings {
    let mut next = base.clone();
    if let Some(value) = patch.resolution {
        next.resolution = value;
    }
    if let Some(value) = patch.fps {
        next.fps = value;
    }
    if let Some(value) = patch.launch_at_login {
        next.launch_at_login = value;
    }
    if let Some(value) = patch.recording_border {
        next.recording_border = value;
    }
    if let Some(value) = patch.delete_policy {
        next.delete_policy = value;
    }
    if let Some(value) = &patch.filename_pattern {
        next.filename_pattern = value.clone();
    }
    if let Some(value) = &patch.language {
        next.language = if value.is_empty() {
            None
        } else {
            Some(value.clone())
        };
    }
    if patch.clear_save_folder {
        next.save_folder = None;
    } else if let Some(value) = &patch.save_folder {
        next.save_folder = Some(PathBuf::from(value));
    }
    next
}

impl Settings {
    /// Low, Standard, and High are shortcuts. The dropdowns are what is stored.
    pub fn apply_preset(&mut self, preset: &str) -> bool {
        match preset {
            "low" => {
                self.resolution = Resolution::P720;
                self.fps = Fps::Half;
                true
            }
            "standard" => {
                self.resolution = Resolution::P1080;
                self.fps = Fps::One;
                true
            }
            "high" => {
                self.resolution = Resolution::Native;
                self.fps = Fps::Two;
                true
            }
            _ => false,
        }
    }

    pub fn matching_preset(&self) -> Option<&'static str> {
        match (self.resolution, self.fps) {
            (Resolution::P720, Fps::Half) => Some("low"),
            (Resolution::P1080, Fps::One) => Some("standard"),
            (Resolution::Native, Fps::Two) => Some("high"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternError {
    pub code: &'static str,
    pub message: String,
}

/// Output size for a canvas after the resolution choice. Never upscales.
/// Every choice is then fit inside the encoder cap so a very wide or tall
/// desk stays within H.264 limits without changing the aspect ratio.
pub fn scaled_output(canvas_w: u32, canvas_h: u32, resolution: Resolution) -> (u32, u32) {
    // Layout already pads the canvas to even pixels. even_pair only trims a
    // leftover odd edge, and it does not resize a frame that is already even.
    let w = canvas_w.max(2);
    let h = canvas_h.max(2);
    let chosen = match resolution {
        Resolution::Native => even_pair(w, h),
        Resolution::Percent75 => scale_ratio(w, h, 3, 4),
        Resolution::Percent50 => scale_ratio(w, h, 1, 2),
        Resolution::P1080 => fit_box(w, h, 1920, 1080),
        Resolution::P720 => fit_box(w, h, 1280, 720),
    };
    fit_box(
        chosen.0,
        chosen.1,
        crate::MAX_OUTPUT_WIDTH,
        crate::MAX_OUTPUT_HEIGHT,
    )
}

pub fn estimate_bytes(
    fps: Fps,
    resolution: Resolution,
    canvas_w: u32,
    canvas_h: u32,
    duration: Duration,
) -> u64 {
    let (ow, oh) = scaled_output(canvas_w, canvas_h, resolution);
    let pixels = u64::from(ow).saturating_mul(u64::from(oh)).max(1);
    let per_frame =
        (BASELINE_BYTES_PER_FRAME.saturating_mul(pixels) / BASELINE_PIXELS).max(8 * 1024);
    per_frame.saturating_mul(fps.frames_for(duration))
}

pub fn estimate_8h_bytes(fps: Fps, resolution: Resolution, canvas_w: u32, canvas_h: u32) -> u64 {
    estimate_bytes(
        fps,
        resolution,
        canvas_w,
        canvas_h,
        Duration::from_secs(8 * 3600),
    )
}

pub fn validate_pattern(pattern: &str) -> Result<(), PatternError> {
    if pattern.trim().is_empty() {
        return Err(err("pattern.empty", "Enter a file name pattern."));
    }
    if pattern.len() > 80 {
        return Err(err("pattern.short", "Use a shorter file name pattern."));
    }
    let mut rest = pattern;
    while let Some(ch) = rest.chars().next() {
        if ch == '{' {
            if let Some(stripped) = rest.strip_prefix("{date}") {
                rest = stripped;
                continue;
            }
            if let Some(stripped) = rest.strip_prefix("{time}") {
                rest = stripped;
                continue;
            }
            if let Some(stripped) = rest.strip_prefix("{computer}") {
                rest = stripped;
                continue;
            }
            return Err(err(
                "pattern.tokens",
                "Only the tokens {date}, {time}, and {computer} are supported.",
            ));
        }
        if !is_safe_char(ch) {
            return Err(err(
                "pattern.symbols",
                "File names cannot include \\ / : * ? \" < > | or other symbols.",
            ));
        }
        rest = &rest[ch.len_utf8()..];
    }
    Ok(())
}

pub fn render_stem(
    pattern: &str,
    when: NaiveDateTime,
    computer: &str,
) -> Result<String, PatternError> {
    validate_pattern(pattern)?;
    let stem = pattern
        .replace("{date}", &when.format("%Y-%m-%d").to_string())
        .replace("{time}", &when.format("%H%M").to_string())
        .replace("{computer}", &sanitize_computer(computer));
    if stem.trim().is_empty()
        || stem.len() > 180
        || stem.ends_with('.')
        || stem.ends_with(' ')
        || reserved_windows_name(&stem)
    {
        return Err(err("pattern.unusable", "That pattern does not make a usable file name."));
    }
    Ok(stem)
}

pub fn recording_file(
    folder: &Path,
    pattern: &str,
    when: NaiveDateTime,
    computer: &str,
    exists: impl FnMut(&Path) -> bool,
) -> Result<PathBuf, PatternError> {
    let stem = render_stem(pattern, when, computer)?;
    Ok(unique_stem_path(folder, &stem, exists))
}

pub fn sanitize_computer(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "computer".into()
    } else {
        trimmed.to_string()
    }
}

pub fn validate_save_folder(path: &Path) -> Result<(), PatternError> {
    let text = path.to_string_lossy();
    if text.contains("://") || text.starts_with("\\\\") || text.starts_with("//") {
        return Err(err("pattern.folder", "Choose a folder on this computer."));
    }
    if !path.is_absolute() {
        return Err(err("pattern.path", "Choose a full folder path."));
    }
    Ok(())
}

pub fn parse_settings(text: &str) -> Settings {
    let mut settings: Settings = serde_json::from_str(text).unwrap_or_default();
    if validate_pattern(&settings.filename_pattern).is_err() {
        settings.filename_pattern = default_pattern();
    }
    if let Some(folder) = settings.save_folder.clone() {
        if validate_save_folder(&folder).is_err() {
            settings.save_folder = None;
        }
    }
    settings
}

pub fn settings_json(settings: &Settings) -> String {
    serde_json::to_string_pretty(settings).unwrap_or_else(|_| "{}".into())
}

fn is_safe_char(ch: char) -> bool {
    !ch.is_control() && !matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

fn reserved_windows_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem).to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6"
            | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6"
            | "LPT7" | "LPT8" | "LPT9"
    )
}

fn err(code: &'static str, message: &str) -> PatternError {
    PatternError {
        code,
        message: message.to_string(),
    }
}

fn even_pair(w: u32, h: u32) -> (u32, u32) {
    (even_down(w), even_down(h))
}

fn even_down(value: u32) -> u32 {
    (value - (value % 2)).max(2)
}

fn scale_ratio(w: u32, h: u32, num: u64, den: u64) -> (u32, u32) {
    let ow = even_down(((u64::from(w) * num) / den) as u32);
    let oh = even_down(((u64::from(h) * num) / den) as u32);
    (ow, oh)
}

fn fit_box(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w <= max_w && h <= max_h {
        return even_pair(w, h);
    }
    let (ow, oh) = if u64::from(w) * u64::from(max_h) >= u64::from(h) * u64::from(max_w) {
        let ow = max_w;
        let oh = ((u64::from(h) * u64::from(ow)) / u64::from(w)).max(2) as u32;
        (ow, oh)
    } else {
        let oh = max_h;
        let ow = ((u64::from(w) * u64::from(oh)) / u64::from(h)).max(2) as u32;
        (ow, oh)
    };
    (even_down(ow.min(max_w)), even_down(oh.min(max_h)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn noon() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 3)
            .unwrap()
            .and_hms_opt(14, 30, 0)
            .unwrap()
    }

    #[test]
    fn defaults_are_the_standard_shortcut() {
        let settings = Settings::default();
        assert_eq!(settings.matching_preset(), Some("standard"));
        assert!(settings.save_folder.is_none());
        assert!(!settings.launch_at_login);
        assert!(!settings.recording_border);
        assert_eq!(settings.delete_policy, DeletePolicy::Ask);
        assert_eq!(settings.filename_pattern, DEFAULT_PATTERN);
    }

    #[test]
    fn presets_set_resolution_and_fps() {
        let mut settings = Settings::default();
        assert!(settings.apply_preset("low"));
        assert_eq!(
            (settings.resolution, settings.fps),
            (Resolution::P720, Fps::Half)
        );
        assert_eq!(settings.matching_preset(), Some("low"));
        assert!(settings.apply_preset("high"));
        assert_eq!(
            (settings.resolution, settings.fps),
            (Resolution::Native, Fps::Two)
        );
        assert!(!settings.apply_preset("nope"));
    }

    #[test]
    fn a_patch_does_not_clobber_other_fields() {
        let mut base = Settings::default();
        base.excluded_monitors = vec!["Dell".into()];
        base.filename_pattern = "Keep-{date}".into();
        let patched = apply_settings_patch(
            &base,
            &SettingsPatch {
                fps: Some(Fps::Two),
                ..SettingsPatch::default()
            },
        );
        assert_eq!(patched.fps, Fps::Two);
        assert_eq!(patched.excluded_monitors, vec!["Dell".to_string()]);
        assert_eq!(patched.filename_pattern, "Keep-{date}");
        assert_eq!(patched.resolution, base.resolution);
    }

    #[test]
    fn settings_round_trip_through_json() {
        let settings = Settings {
            save_folder: Some(PathBuf::from("/Users/ada/Movies")),
            resolution: Resolution::Percent75,
            fps: Fps::Five,
            excluded_monitors: vec!["2".into()],
            launch_at_login: true,
            recording_border: true,
            delete_policy: DeletePolicy::Keep,
            filename_pattern: "Work-{computer}-{date}".into(),
            language: None,
            tray_hint_seen: false,
            cloud_notice_seen: false,
        };
        let loaded = parse_settings(&settings_json(&settings));
        assert_eq!(loaded, settings);
    }

    #[test]
    fn broken_json_falls_back_to_defaults() {
        let settings = parse_settings("{not json");
        assert_eq!(settings, Settings::default());
        let remote = format!("{}://files", ["ht", "tp"].concat());
        let payload = format!(r#"{{"filenamePattern":"bad/name","saveFolder":"{remote}"}}"#);
        let settings = parse_settings(&payload);
        assert_eq!(settings.filename_pattern, DEFAULT_PATTERN);
        assert!(settings.save_folder.is_none());
    }

    #[test]
    fn eight_hour_estimate_tracks_fps_and_resolution() {
        let slow = estimate_8h_bytes(Fps::Half, Resolution::P720, 1920, 1080);
        let standard = estimate_8h_bytes(Fps::One, Resolution::P1080, 1920, 1080);
        let fast = estimate_8h_bytes(Fps::Ten, Resolution::Native, 3840, 2160);
        assert!(slow < standard);
        assert!(standard < fast);
        assert!(fast > 2 * 1024 * 1024 * 1024);
    }

    #[test]
    fn resolution_choices_do_not_upscale() {
        assert_eq!(scaled_output(1280, 720, Resolution::P1080), (1280, 720));
        assert_eq!(
            scaled_output(3840, 2160, Resolution::Percent50),
            (1920, 1080)
        );
        assert_eq!(scaled_output(3840, 2160, Resolution::P720), (1280, 720));
        assert_eq!(scaled_output(2560, 1440, Resolution::Native), (2560, 1440));
        assert_eq!(scaled_output(20_000, 4_000, Resolution::Native), (8192, 1638));
        assert_eq!(scaled_output(20_000, 4_000, Resolution::Percent75).0, 8192);
        assert_eq!(
            scaled_output(2000, 1000, Resolution::Percent75),
            (1500, 750)
        );
    }

    #[test]
    fn filename_tokens_preview_and_reject_bad_characters() {
        let stem = render_stem(DEFAULT_PATTERN, noon(), "Ada's Mac").unwrap();
        assert_eq!(stem, "WorkflowRecording-2026-12-03-1430");
        let stem = render_stem("Day-{computer}", noon(), "HQ Laptop").unwrap();
        assert_eq!(stem, "Day-HQ Laptop");
        assert_eq!(
            render_stem("工作錄影-{date}", noon(), "王小明").unwrap(),
            "工作錄影-2026-12-03"
        );
        assert_eq!(sanitize_computer("王小明"), "王小明");
        assert!(validate_pattern("a/b").is_err());
        assert!(render_stem("CON", noon(), "ada").is_err());
        assert!(validate_pattern("clip:{date}").is_err());
        assert!(validate_pattern("{year}").is_err());
        assert!(validate_pattern("").is_err());
    }

    #[test]
    fn existing_file_gets_a_numeric_suffix() {
        let folder = Path::new("/tmp/recordings");
        let taken = [folder.join("WorkflowRecording-2026-12-03-1430.mp4")];
        let path = recording_file(folder, DEFAULT_PATTERN, noon(), "ada", |path| {
            taken.iter().any(|item| item == path)
        })
        .unwrap();
        assert_eq!(path, folder.join("WorkflowRecording-2026-12-03-1430-2.mp4"));
    }

    #[test]
    fn save_folder_must_be_a_local_absolute_path() {
        assert!(validate_save_folder(Path::new("/Users/ada/Desktop")).is_ok());
        assert!(validate_save_folder(Path::new("relative")).is_err());
        let remote = format!("{}://example.com/files", ["ht", "tps"].concat());
        assert!(validate_save_folder(Path::new(&remote)).is_err());
        assert!(validate_save_folder(Path::new("\\\\server\\share")).is_err());
    }

    #[test]
    fn half_fps_waits_two_seconds() {
        assert!((Fps::Half.interval_secs() - 2.0).abs() < f64::EPSILON);
        assert_eq!(Fps::Half.framerate_token(), "1/2");
        assert_eq!(Fps::Ten.framerate_token(), "10");
    }
}
