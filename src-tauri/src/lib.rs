//! Berry Workflow Recorder.
//!
//! The process records local screens and writes a file on the Desktop.
//! The only socket is the update check in `update`. See VERIFY.md.

mod autostart;
mod instance;
mod border;
mod capture;
mod commands;
mod disk;
mod displays;
mod engine;
mod i18n;
mod live;
mod nap;
mod logutil;
#[cfg(target_os = "macos")]
mod mac_capture;
mod model;
mod paths;
mod permission;
mod settings_file;
mod store;
mod ui;
mod update;

use model::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

static EXIT_REQUESTS: AtomicU32 = AtomicU32::new(0);

pub fn exit_requests() -> u32 {
    EXIT_REQUESTS.load(Ordering::SeqCst)
}
use std::time::Duration;
use tauri::{Manager, RunEvent, WindowEvent};

pub fn run() {
    #[cfg(windows)]
    enable_per_monitor_dpi();
    i18n::init();
    #[cfg(windows)]
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        ui::WEBVIEW_LOCKDOWN,
    );

    let _instance = match instance::acquire(&paths::data_dir()) {
        instance::Startup::Primary(lock) => lock,
        instance::Startup::ExitQuietly => return,
    };

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::start_recording,
            commands::pause_or_resume,
            commands::stop_recording,
            commands::refresh_monitors,
            commands::set_monitor_included,
            commands::pick_save_folder,
            commands::use_desktop_folder,
            commands::use_local_recordings,
            commands::open_sessions_folder,
            commands::save_settings,
            commands::apply_preset,
            commands::preview_filename,
            commands::open_recording_folder,
            commands::open_saved_file,
            commands::dismiss_notice,
            commands::retry_pending_save,
            commands::delete_latest_recording,
            commands::ack_first_run,
            commands::interface_copy,
            commands::set_language,
            commands::open_update,
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    ui::hide_window_keep_running(window);
                }
            }
        })
        .setup(|app| {
            #[cfg(target_os = "macos")]
            let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);

            let (tx, rx) = mpsc::channel::<Command>();
            ui::install(app.handle(), tx)?;
            let worker = app.handle().clone();
            std::thread::Builder::new()
                .name("recorder-engine".into())
                .spawn(move || engine::run(worker, rx))
                .map_err(|err| -> Box<dyn std::error::Error> { Box::new(err) })?;

            i18n::init();
            displays::start();
            update::start(env!("CARGO_PKG_VERSION").to_string());
            let watcher = app.handle().clone();
            std::thread::Builder::new()
                .name("show-request".into())
                .spawn(move || loop {
                    std::thread::sleep(Duration::from_millis(250));
                    if instance::take_show_request(&paths::data_dir()) {
                        let app = watcher.clone();
                        let _ = watcher.run_on_main_thread(move || ui::show_main(&app));
                    }
                    if instance::take_quit_request(&paths::data_dir()) {
                        let app = watcher.clone();
                        let _ = watcher.run_on_main_thread(move || {
                            ui::send_command(&app, Command::Quit);
                        });
                    }
                })
                .map_err(|err| -> Box<dyn std::error::Error> { Box::new(err) })?;
            ui::show_main(app.handle());
            commands::migrate_mac_save_folder();
            let settings = settings_file::load();
            if settings.launch_at_login {
                autostart::set_enabled(true);
            }
            if let Ok(exe) = std::env::current_exe() {
                if recorder_core::mac_app_needs_applications(&exe) {
                    ui::dialog(
                        &i18n::t("dialog.translocated.title"),
                        &i18n::t("dialog.translocated.body"),
                    );
                }
            }
            note_permission_after_update();
            #[cfg(target_os = "macos")]
            mac_capture::watch_power_off(request_quit_from_power_off);
            maybe_leave_cloud_desktop();
            let _ = commands::refresh_monitors();
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start Berry Workflow Recorder")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = &event {
                ui::show_main(app);
            }
            if let RunEvent::ExitRequested { api, .. } = event {
                let allow = app
                    .try_state::<ui::Shared>()
                    .map(|state| state.allow_exit.load(std::sync::atomic::Ordering::SeqCst))
                    .unwrap_or(false);
                if allow {
                    return;
                }
                api.prevent_exit();
                let requests = EXIT_REQUESTS.fetch_add(1, Ordering::SeqCst) + 1;
                if requests == 1 {
                    if let Some(state) = app.try_state::<ui::Shared>() {
                        if let Ok(tx) = state.commands.lock() {
                            let _ = tx.send(Command::Quit);
                        }
                    }
                    let watchdog = app.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(20));
                        let handle = watchdog.clone();
                        let _ = watchdog.run_on_main_thread(move || {
                            ui::allow_exit_and_quit(&handle);
                            #[cfg(target_os = "macos")]
                            mac_capture::reply_terminate();
                        });
                    });
                }
            }
        });

    // Keep the lock fd open for the whole process. `file` is dropped here only
    // after the event loop returns, which is process shutdown.
    drop(_instance);
}

#[cfg(target_os = "macos")]
extern "C" fn request_quit_from_power_off() {
    let dir = paths::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("quit.request"), b"1");
}

/// An ad-hoc signature changes on every build, so Screen Recording may be off
/// after an update even though the old switch still looks on.
fn note_permission_after_update() {
    #[cfg(target_os = "macos")]
    {
        let path = paths::data_dir().join("seen-version.txt");
        let current = env!("CARGO_PKG_VERSION");
        let previous = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::create_dir_all(paths::data_dir());
        let _ = std::fs::write(&path, current);
        if !previous.trim().is_empty()
            && previous.trim() != current
            && !permission::screen_recording_allowed()
        {
            ui::permission_dialog(true);
        }
    }
}

fn maybe_leave_cloud_desktop() {
    let mut settings = settings_file::load();
    if settings.cloud_notice_seen || settings.save_folder.is_some() {
        return;
    }
    let desktop = paths::desktop_dir();
    let cloud = recorder_core::cloud_sync_hint(&desktop).or_else(|| {
        dirs::home_dir()
            .filter(|home| recorder_core::icloud_desktop_and_documents(home))
            .map(|_| "iCloud")
    });
    if cloud.is_none() {
        return;
    }
    #[cfg(target_os = "macos")]
    let folder = paths::mac_movies_dir();
    #[cfg(not(target_os = "macos"))]
    let folder = paths::data_dir().join("Recordings");
    let _ = std::fs::create_dir_all(&folder);
    settings.save_folder = Some(folder);
    settings.cloud_notice_seen = true;
    settings_file::save(&settings);
    ui::dialog(
        &i18n::t("cloud.title"),
        &i18n::t("cloud.body"),
    );
}

/// Physical pixels for GDI capture. Must run before any window is created.
#[cfg(windows)]
fn enable_per_monitor_dpi() {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    }
    // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
    unsafe {
        SetProcessDpiAwarenessContext(-4);
    }
}

