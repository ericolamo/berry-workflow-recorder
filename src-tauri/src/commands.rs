//! Commands for the local window. They read files and the in-memory session only.

use crate::autostart;
use crate::live;
use crate::model::{Command, Phase};
use crate::paths;
use crate::settings_file;
use crate::store;
use crate::ui;
use chrono::Local;
use recorder_core::{
    estimate_8h_bytes, layout_monitors, render_stem, validate_pattern, validate_save_folder,
    Layout, MonitorInput, OutputLimits, Settings, REFERENCE_CANVAS_HEIGHT, REFERENCE_CANVAS_WIDTH,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorSnap {
    id: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    included: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingSnap {
    name: String,
    path: String,
    bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    phase: &'static str,
    elapsed_ms: u64,
    estimated_bytes: u64,
    estimate_8h_bytes: u64,
    monitors: Vec<MonitorSnap>,
    canvas_width: u32,
    canvas_height: u32,
    last_recording: Option<RecordingSnap>,
    settings: Settings,
    filename_preview: String,
    filename_error: Option<String>,
    preset: Option<&'static str>,
    save_folder_display: String,
    delete_enabled: bool,
    notice: Option<NoticeSnap>,
    version: String,
    language: String,
    update_available: bool,
    update_version: String,
    update_features_en: Vec<String>,
    update_features_zh_tw: Vec<String>,
    sessions_folder: String,
    local_recordings: String,
    cloud_hint: String,
    pace_warning: bool,
    lock_hold: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeSnap {
    title: String,
    body: String,
    path: String,
    can_retry: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NameCheck {
    ok: bool,
    preview: String,
    error: Option<String>,
}

#[tauri::command]
pub fn snapshot() -> Snapshot {
    let settings = settings_file::load();
    let live = live::read();
    let (monitors, canvas_w, canvas_h) = diagram(&live.monitors, &settings.excluded_monitors);
    let (canvas_w, canvas_h) = if canvas_w == 0 {
        (REFERENCE_CANVAS_WIDTH, REFERENCE_CANVAS_HEIGHT)
    } else {
        (canvas_w, canvas_h)
    };
    let folder = resolved_folder(&settings);
    let computer = computer_name();
    let name = render_stem(
        &settings.filename_pattern,
        Local::now().naive_local(),
        &computer,
    );
    let offer = crate::update::offer();
    Snapshot {
        phase: phase_name(live.phase),
        elapsed_ms: u64::try_from(live.elapsed.as_millis()).unwrap_or(u64::MAX),
        estimated_bytes: live.estimated_bytes,
        estimate_8h_bytes: session_day_estimate(&live, settings.fps, settings.resolution, canvas_w, canvas_h),
        monitors,
        canvas_width: canvas_w,
        canvas_height: canvas_h,
        last_recording: latest_recording(),
        preset: settings.matching_preset(),
        filename_preview: name
            .as_ref()
            .map(|stem| format!("{stem}.mp4"))
            .unwrap_or_default(),
        filename_error: name.err().map(|err| pattern_text(&err)),
        save_folder_display: folder.display().to_string(),
        delete_enabled: settings.delete_policy == recorder_core::DeletePolicy::Ask
            && store::latest().is_some(),
        notice: live.notice.as_ref().map(|notice| NoticeSnap {
            title: notice.title.clone(),
            body: notice.body.clone(),
            path: notice
                .path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            can_retry: notice.can_retry,
        }),
        settings,
        version: crate::update::display_version(env!("CARGO_PKG_VERSION")),
        language: crate::i18n::language(),
        update_available: offer.is_some(),
        update_version: offer
            .as_ref()
            .map(|item| crate::update::display_version(&item.version))
            .unwrap_or_default(),
        update_features_en: offer
            .as_ref()
            .map(|item| item.features_en.clone())
            .unwrap_or_default(),
        update_features_zh_tw: offer
            .as_ref()
            .map(|item| item.features_zh_tw.clone())
            .unwrap_or_default(),
        sessions_folder: paths::sessions_dir().display().to_string(),
        local_recordings: paths::data_dir().join("Recordings").display().to_string(),
        cloud_hint: recorder_core::cloud_sync_hint(&folder)
            .or_else(|| {
                dirs::home_dir()
                    .filter(|home| recorder_core::icloud_desktop_and_documents(home))
                    .filter(|_| folder == crate::paths::desktop_dir())
                    .map(|_| "iCloud")
            })
            .unwrap_or("")
            .to_string(),
        pace_warning: live::read().pace_warning,
        lock_hold: live::read().lock_hold,
    }
}

#[tauri::command]
pub fn start_recording(app: AppHandle) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(crate::permission::ensure_screen_recording());
    })
    .map_err(|err| err.to_string())?;
    if let Err(message) = rx.recv().map_err(|err| err.to_string())? {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _ = handle;
            ui::permission_dialog(false);
        });
        return Err(message);
    }
    ui::send_command(&app, Command::Start);
    Ok(())
}

#[tauri::command]
pub fn pause_or_resume(app: AppHandle) {
    let phase = live::read().phase;
    let command = if phase == Phase::Paused {
        Command::Resume
    } else {
        Command::Pause
    };
    ui::send_command(&app, command);
}

#[tauri::command]
pub fn stop_recording(app: AppHandle) {
    ui::send_command(&app, Command::Stop);
}

#[tauri::command]
pub fn refresh_monitors() -> Result<(), String> {
    let desktop = crate::capture::Desktop::open()?;
    live::set_monitors(desktop.inputs().to_vec());
    Ok(())
}

#[tauri::command]
pub fn set_monitor_included(app: AppHandle, id: String, included: bool) -> Settings {
    let settings = settings_file::update(|settings| {
        if included {
            settings.excluded_monitors.retain(|item| item != &id);
        } else if !settings.excluded_monitors.iter().any(|item| item == &id) {
            settings.excluded_monitors.push(id.clone());
        }
    });
    ui::send_command(
        &app,
        Command::Exclusions(settings.excluded_monitors.clone()),
    );
    settings
}

#[tauri::command]
pub fn pick_save_folder(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let picked = rfd::FileDialog::new()
            .set_title(crate::i18n::t("dialog.pickFolder"))
            .pick_folder();
        let _ = tx.send(picked);
    })
    .map_err(|err| err.to_string())?;
    let Some(folder) = rx.recv().map_err(|err| err.to_string())? else {
        return Ok(None);
    };
    validate_save_folder(&folder).map_err(|err| err.message)?;
    if let Err(message) = recorder_core::probe_writable(&folder) {
        warn_unwritable(&folder, &message);
    }
    let mut settings = settings_file::load();
    settings.save_folder = Some(folder.clone());
    settings_file::save(&settings);
    Ok(Some(folder.display().to_string()))
}

#[tauri::command]
pub fn use_desktop_folder() -> String {
    let mut settings = settings_file::load();
    #[cfg(target_os = "macos")]
    {
        settings.save_folder = Some(paths::desktop_dir());
    }
    #[cfg(not(target_os = "macos"))]
    {
        settings.save_folder = None;
    }
    settings_file::save(&settings);
    let folder = resolved_folder(&settings);
    if let Err(message) = recorder_core::probe_writable(&folder) {
        warn_unwritable(&folder, &message);
    }
    folder.display().to_string()
}

#[tauri::command]
pub fn use_local_recordings() -> String {
    let folder = paths::data_dir().join("Recordings");
    let _ = std::fs::create_dir_all(&folder);
    let mut settings = settings_file::load();
    settings.save_folder = Some(folder.clone());
    settings.cloud_notice_seen = true;
    settings_file::save(&settings);
    folder.display().to_string()
}

#[tauri::command]
pub fn open_sessions_folder() -> Result<(), String> {
    let folder = paths::sessions_dir();
    let _ = std::fs::create_dir_all(&folder);
    open_folder(&folder)
}

fn warn_unwritable(folder: &Path, message: &str) {
    let body = if message.contains("Controlled folder access") {
        crate::i18n::fill(
            "dialog.folder.refused",
            &[
                ("path", &folder.display().to_string()),
                ("protection", &crate::i18n::t("dialog.protection")),
            ],
        )
    } else {
        #[cfg(target_os = "macos")]
        {
            format!("{message}\n\n{}", crate::i18n::t("dialog.folder.mac"))
        }
        #[cfg(not(target_os = "macos"))]
        message.to_string()
    };
    live::set_notice(Some(live::Notice {
        title: crate::i18n::t("dialog.folder.title"),
        body,
        path: Some(folder.to_path_buf()),
        can_retry: false,
    }));
}

#[tauri::command]
pub fn save_settings(app: AppHandle, patch: recorder_core::SettingsPatch) -> Result<Settings, String> {
    if let Some(pattern) = &patch.filename_pattern {
        validate_pattern(pattern).map_err(|err| pattern_text(&err))?;
    }
    if let Some(folder) = &patch.save_folder {
        validate_save_folder(std::path::Path::new(folder)).map_err(|err| pattern_text(&err))?;
    }
    let border = patch.recording_border;
    let login = patch.launch_at_login;
    let settings = settings_file::update(|current| {
        *current = recorder_core::apply_settings_patch(current, &patch);
    });
    if let Some(enabled) = login {
        autostart::set_enabled(enabled);
        #[cfg(target_os = "macos")]
        if enabled && autostart::login_status() == 2 {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                ui::dialog(
                    &crate::i18n::t("toggle.login"),
                    &crate::i18n::t("toggle.login.approval"),
                );
                let _ = handle;
            });
        }
    }
    if let Some(enabled) = border {
        ui::send_command(&app, Command::Border(enabled));
    }
    Ok(settings)
}

#[tauri::command]
pub fn apply_preset(name: String) -> Result<Settings, String> {
    let mut known = false;
    let settings = settings_file::update(|settings| {
        known = settings.apply_preset(&name);
    });
    if !known {
        return Err(crate::i18n::t("preset.unknown"));
    }
    Ok(settings)
}

#[tauri::command]
pub fn preview_filename(pattern: String) -> NameCheck {
    match render_stem(&pattern, Local::now().naive_local(), &computer_name()) {
        Ok(stem) => NameCheck {
            ok: true,
            preview: format!("{stem}.mp4"),
            error: None,
        },
        Err(err) => NameCheck {
            ok: false,
            preview: String::new(),
            error: Some(pattern_text(&err)),
        },
    }
}

#[tauri::command]
pub fn open_recording_folder() -> Result<(), String> {
    let folder = store::latest()
        .and_then(|path| path.parent().map(PathBuf::from))
        .or_else(|| {
            live::read()
                .notice
                .and_then(|notice| notice.path)
                .and_then(|path| {
                    if path.is_dir() {
                        Some(path)
                    } else {
                        path.parent().map(PathBuf::from)
                    }
                })
        })
        .unwrap_or_else(|| resolved_folder(&settings_file::load()));
    open_folder(&folder)
}

#[tauri::command]
pub fn open_saved_file() -> Result<(), String> {
    let path = store::latest()
        .or_else(|| live::read().notice.and_then(|notice| notice.path))
        .ok_or_else(|| crate::i18n::t("dialog.noFile"))?;
    open_target(&path, true)
}

#[tauri::command]
pub fn dismiss_notice() {
    live::set_notice(None);
}

#[tauri::command]
pub fn retry_pending_save(app: AppHandle) {
    ui::send_command(&app, crate::model::Command::Recover);
}

#[tauri::command]
pub fn delete_latest_recording(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || ui::delete_latest(&handle));
}

#[tauri::command]
pub fn ack_first_run() {
    store::mark_first_run_done();
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyBundle {
    language: String,
    strings: std::collections::BTreeMap<String, String>,
}

#[tauri::command]
pub fn interface_copy() -> CopyBundle {
    CopyBundle {
        language: crate::i18n::language(),
        strings: crate::i18n::bundle(),
    }
}

#[tauri::command]
pub fn set_language(app: AppHandle, language: String) -> Result<String, String> {
    if language != "en" && language != "zh-TW" {
        return Err("unknown language".into());
    }
    settings_file::update(|settings| {
        settings.language = Some(language.clone());
    });
    crate::i18n::apply(Some(language.clone()));
    ui::relabel(&app);
    Ok(language)
}

#[tauri::command]
pub fn open_update(app: AppHandle) -> Result<(), String> {
    let Some(offer) = crate::update::offer() else {
        return Ok(());
    };
    crate::update::open_in_browser(&offer.url)?;
    #[cfg(target_os = "macos")]
    {
        let _ = app.run_on_main_thread(move || {
            ui::dialog(
                &crate::i18n::t("dialog.update.mac.title"),
                &crate::i18n::t("dialog.update.mac.body"),
            );
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
    Ok(())
}

fn diagram(monitors: &[MonitorInput], excluded: &[String]) -> (Vec<MonitorSnap>, u32, u32) {
    let Ok(layout) = layout_monitors(
        monitors,
        OutputLimits {
            max_width: 16_384,
            max_height: 16_384,
        },
    ) else {
        return (Vec::new(), 0, 0);
    };
    let snaps = placed(&layout, excluded);
    (snaps, layout.canvas_width, layout.canvas_height)
}

fn placed(layout: &Layout, excluded: &[String]) -> Vec<MonitorSnap> {
    layout
        .monitors
        .iter()
        .map(|monitor| MonitorSnap {
            id: monitor.id.clone(),
            x: monitor.canvas_x,
            y: monitor.canvas_y,
            width: monitor.width,
            height: monitor.height,
            included: !excluded.iter().any(|id| id == &monitor.id),
        })
        .collect()
}

fn latest_recording() -> Option<RecordingSnap> {
    let path = store::latest()?;
    let bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    Some(RecordingSnap {
        name,
        path: path.display().to_string(),
        bytes,
    })
}

#[cfg(target_os = "macos")]
fn mac_marker_path() -> PathBuf {
    paths::data_dir().join("mac-save-default")
}

#[cfg(target_os = "macos")]
fn mac_movies_default() -> bool {
    std::fs::read_to_string(mac_marker_path())
        .map(|text| text.trim() == "movies")
        .unwrap_or(false)
}

/// Existing installs with no folder chosen were saving to the Desktop.
/// A brand-new Mac install is marked so later settings writes do not look
/// like that upgrade.
pub fn migrate_mac_save_folder() {
    #[cfg(target_os = "macos")]
    {
        let marker = mac_marker_path();
        if marker.is_file() {
            return;
        }
        let _ = std::fs::create_dir_all(paths::data_dir());
        if settings_file::exists() {
            let mut settings = settings_file::load();
            if settings.save_folder.is_none() {
                settings.save_folder = Some(paths::desktop_dir());
                settings_file::save(&settings);
            }
            let _ = std::fs::write(&marker, b"desktop");
        } else {
            let _ = std::fs::write(&marker, b"movies");
        }
    }
}

pub fn resolved_folder(settings: &Settings) -> PathBuf {
    if let Some(folder) = &settings.save_folder {
        if folder.is_dir() {
            return folder.clone();
        }
    }
    #[cfg(target_os = "macos")]
    {
        // A brand-new install has no settings file yet. An upgraded install
        // stores the Desktop explicitly, so None here means Movies.
        let folder = if settings_file::exists() && !mac_movies_default() {
            paths::desktop_dir()
        } else {
            paths::mac_movies_dir()
        };
        let _ = std::fs::create_dir_all(&folder);
        return folder;
    }
    #[cfg(not(target_os = "macos"))]
    paths::desktop_dir()
}

pub fn computer_name() -> String {
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        if !name.trim().is_empty() {
            return name;
        }
    }
    if let Ok(name) = std::env::var("HOSTNAME") {
        if !name.trim().is_empty() {
            return name;
        }
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let mut buffer = [0u8; 256];
        let rc = unsafe { gethostname(buffer.as_mut_ptr() as *mut i8, buffer.len()) };
        if rc == 0 {
            let end = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
            let name = String::from_utf8_lossy(&buffer[..end]).trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    String::from("computer")
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
extern "C" {
    fn gethostname(buffer: *mut i8, len: usize) -> i32;
}

fn open_folder(folder: &Path) -> Result<(), String> {
    open_target(folder, false)
}

fn open_target(path: &Path, file: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        if file {
            return open_with_shell(path);
        }
        recorder_core::command("explorer")
            .arg(path)
            .spawn()
            .map_err(|err| err.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = file;
        recorder_core::command("open")
            .arg(path)
            .spawn()
            .map_err(|err| err.to_string())?;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (path, file);
        return Err("Opening a file is available on Windows and macOS.".into());
    }
    Ok(())
}

/// Arguments for opening a file. Windows uses ShellExecute, not `cmd /C start`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn shell_open_file(path: &str) -> (&'static str, Vec<String>) {
    ("open", vec![path.to_string()])
}

#[cfg(windows)]
fn open_with_shell(path: &Path) -> Result<(), String> {
    let (_verb, args) = shell_open_file(&path.display().to_string());
    windows_shell_execute(args.first().map(String::as_str).unwrap_or(""))
}

#[cfg(windows)]
fn windows_shell_execute(path: &str) -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            params: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let operation: Vec<u16> = "open\0".encode_utf16().collect();
    let mut file: Vec<u16> = path.encode_utf16().collect();
    file.push(0);
    let status = unsafe {
        ShellExecuteW(0, operation.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1)
    };
    if status > 32 {
        Ok(())
    } else {
        Err(crate::i18n::t("dialog.openFail"))
    }
}

#[cfg(test)]
mod shell_tests {
    use super::shell_open_file;

    #[test]
    fn opening_a_file_does_not_go_through_cmd() {
        let (verb, args) = shell_open_file(r"C:\Users\王小明 O'Brien\a & b%.mp4");
        assert_eq!(verb, "open");
        assert_eq!(args.len(), 1);
        assert!(args[0].contains('&'));
        assert!(args[0].contains('王'));
    }
}

fn session_day_estimate(
    live: &crate::live::LiveSnapshot,
    fps: recorder_core::Fps,
    resolution: recorder_core::Resolution,
    canvas_w: u32,
    canvas_h: u32,
) -> u64 {
    if matches!(live.phase, Phase::Recording | Phase::Paused) && live.bytes_per_frame > 0 {
        let interval = live.frame_interval.as_secs_f64().max(0.05);
        let frames = ((8.0 * 3600.0) / interval).round() as u64;
        return live.bytes_per_frame.saturating_mul(frames);
    }
    estimate_8h_bytes(fps, resolution, canvas_w, canvas_h)
}

fn pattern_text(err: &recorder_core::PatternError) -> String {
    crate::i18n::t(err.code)
}

fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => "idle",
        Phase::Recording => "recording",
        Phase::Paused => "paused",
        Phase::Saving => "saving",
    }
}

pub fn recording_target() -> (PathBuf, String, String) {
    let settings = settings_file::load();
    let folder = resolved_folder(&settings);
    (folder, settings.filename_pattern, computer_name())
}
