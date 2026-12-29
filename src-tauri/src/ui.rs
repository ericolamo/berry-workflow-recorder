//! Tray menu and the main window.
//!
//! The window is bundled HTML, CSS, and one local script. It talks to Rust
//! through Tauri's in-process invoke channel. The CSP blocks every network
//! destination. Closing the window hides it; recording keeps running.

use crate::model::{Command, Phase};
use crate::permission;
use crate::store;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::sync::{mpsc, Mutex};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::webview::WebviewWindowBuilder;
use tauri::WebviewUrl;
use tauri::{AppHandle, Manager, Wry};

pub const WEBVIEW_LOCKDOWN: &str = "--disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --disable-client-side-phishing-detection --disable-default-apps --no-pings --disable-breakpad --disable-features=OptimizationHints,MediaRouter,DialMediaRouteProvider";

const ICON_IDLE: &[u8] = include_bytes!("../icons/32x32.png");
const ICON_RECORDING: &[u8] = include_bytes!("../icons/tray-recording.png");
const ICON_PAUSED: &[u8] = include_bytes!("../icons/tray-paused.png");

pub struct Controls {
    pub phase: Phase,
    pub status: MenuItem<Wry>,
    pub start: MenuItem<Wry>,
    pub pause: MenuItem<Wry>,
    pub stop: MenuItem<Wry>,
    pub delete_item: MenuItem<Wry>,
    pub about: MenuItem<Wry>,
    pub quit: MenuItem<Wry>,
}

pub struct Shared {
    pub commands: Mutex<mpsc::Sender<Command>>,
    pub controls: Mutex<Controls>,
    pub allow_exit: AtomicBool,
}

pub fn install(app: &AppHandle, commands: mpsc::Sender<Command>) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", crate::i18n::t("menu.idle"), false, None::<&str>)?;
    let start = MenuItem::with_id(app, "start", crate::i18n::t("menu.start"), true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", crate::i18n::t("menu.pause"), false, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", crate::i18n::t("menu.stop"), false, None::<&str>)?;
    let delete_item = MenuItem::with_id(
        app,
        "delete",
        crate::i18n::t("menu.delete"),
        store::latest().is_some(),
        None::<&str>,
    )?;
    let about = MenuItem::with_id(app, "about", about_label(), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", crate::i18n::t("menu.quit"), true, None::<&str>)?;
    let sep_a = PredefinedMenuItem::separator(app)?;
    let sep_b = PredefinedMenuItem::separator(app)?;
    let sep_c = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &sep_a,
            &start,
            &pause,
            &stop,
            &sep_b,
            &delete_item,
            &about,
            &sep_c,
            &quit,
        ],
    )?;

    let _tray = TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(ICON_IDLE)?)
        .menu(&menu)
        .tooltip(tooltip(Phase::Idle, Duration::ZERO))
        .show_menu_on_left_click(false)
        .icon_as_template(true)
        .on_menu_event(|app, event| handle_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;

    app.manage(Shared {
        commands: Mutex::new(commands),
        controls: Mutex::new(Controls {
            phase: Phase::Idle,
            status,
            start,
            pause,
            stop,
            delete_item,
            about,
            quit,
        }),
        allow_exit: AtomicBool::new(false),
    });
    Ok(())
}

fn handle_menu(app: &AppHandle, id: &str) {
    match id {
        "start" => {
            if permission::ensure_screen_recording().is_err() {
                permission_dialog(false);
                return;
            }
            send_command(app, Command::Start);
        }
        "pause" => {
            let phase = app
                .state::<Shared>()
                .controls
                .lock()
                .expect("controls")
                .phase;
            match phase {
                Phase::Recording => send_command(app, Command::Pause),
                Phase::Paused => send_command(app, Command::Resume),
                _ => {}
            }
        }
        "stop" => send_command(app, Command::Stop),
        "delete" => delete_latest(app),
        "about" => show_main(app),
        "quit" => send_command(app, Command::Quit),
        _ => {}
    }
}

pub fn send_command(app: &AppHandle, command: Command) {
    if let Some(state) = app.try_state::<Shared>() {
        if let Ok(tx) = state.commands.lock() {
            let _ = tx.send(command);
        }
    }
}

pub fn apply_phase(app: &AppHandle, phase: Phase) {
    let Some(state) = app.try_state::<Shared>() else {
        return;
    };
    let controls = state.controls.lock().expect("controls");
    // phase is updated through a second lock below; set_enabled only needs &self.
        let _ = controls.status.set_text(match phase {
        Phase::Idle => crate::i18n::t("menu.idle"),
        Phase::Recording => crate::i18n::t("status.recording"),
        Phase::Paused => crate::i18n::t("status.paused"),
        Phase::Saving => crate::i18n::t("status.saving"),
    });
    let _ = controls.pause.set_text(match phase {
        Phase::Paused => crate::i18n::t("menu.resume"),
        _ => crate::i18n::t("menu.pause"),
    });
    let busy = matches!(phase, Phase::Saving);
    let _ = controls.start.set_enabled(phase == Phase::Idle && !busy);
    let _ = controls
        .pause
        .set_enabled(matches!(phase, Phase::Recording | Phase::Paused));
    let _ = controls
        .stop
        .set_enabled(matches!(phase, Phase::Recording | Phase::Paused));
    let _ = controls.quit.set_enabled(true);
    drop(controls);
    {
        let mut controls = state.controls.lock().expect("controls");
        controls.phase = phase;
    }
    crate::live::set_phase(phase);
    crate::border::sync(app);
    refresh_delete(app);
    if let Some(tray) = app.tray_by_id("main") {
        let bytes = match recorder_core::tray_icon(match phase {
            Phase::Recording | Phase::Saving => "recording",
            Phase::Paused => "paused",
            Phase::Idle => "idle",
        }) {
            recorder_core::TrayIcon::Recording => ICON_RECORDING,
            recorder_core::TrayIcon::Paused => ICON_PAUSED,
            recorder_core::TrayIcon::Idle => ICON_IDLE,
        };
        if let Ok(icon) = Image::from_bytes(bytes) {
            let _ = tray.set_icon(Some(icon));
        }
        let _ = tray.set_icon_as_template(matches!(phase, Phase::Idle));
        let _ = tray.set_tooltip(Some(tooltip(phase, crate::live::read().elapsed)));
    }
}

pub fn refresh_clock(app: &AppHandle) {
    let live = crate::live::read();
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tooltip(live.phase, live.elapsed)));
    }
}

pub fn refresh_delete(app: &AppHandle) {
    let Some(state) = app.try_state::<Shared>() else {
        return;
    };
    let controls = state.controls.lock().expect("controls");
    let saving = controls.phase == Phase::Saving;
    let keep = crate::settings_file::load().delete_policy == recorder_core::DeletePolicy::Keep;
    let _ = controls
        .delete_item
        .set_enabled(!saving && !keep && store::latest().is_some());
}

fn about_label() -> String {
    format!(
        "{} · v{}",
        crate::i18n::t("menu.about"),
        crate::update::display_version(env!("CARGO_PKG_VERSION"))
    )
}

fn format_clock(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

fn tooltip(phase: Phase, elapsed: Duration) -> String {
    let state = match phase {
        Phase::Idle => crate::i18n::t("tooltip.idle"),
        Phase::Recording => crate::i18n::t("tooltip.recording"),
        Phase::Paused => crate::i18n::t("tooltip.paused"),
        Phase::Saving => crate::i18n::t("tooltip.saving"),
    };
    let clock = match phase {
        Phase::Recording | Phase::Paused | Phase::Saving => format!(" · {}", format_clock(elapsed)),
        Phase::Idle => String::new(),
    };
    format!(
        "{} v{} — {state}{clock}",
        crate::i18n::t("app.name"),
        crate::update::display_version(env!("CARGO_PKG_VERSION"))
    )
}

pub fn relabel(app: &AppHandle) {
    let Some(state) = app.try_state::<Shared>() else {
        return;
    };
    let controls = state.controls.lock().expect("controls");
    let phase = controls.phase;
    let _ = controls.start.set_text(crate::i18n::t("menu.start"));
    let _ = controls.stop.set_text(crate::i18n::t("menu.stop"));
    let _ = controls.delete_item.set_text(crate::i18n::t("menu.delete"));
    let _ = controls.about.set_text(about_label());
    let _ = controls.quit.set_text(crate::i18n::t("menu.quit"));
    drop(controls);
    apply_phase(app, phase);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_title(&crate::i18n::t("window.title"));
    }
}

pub fn dialog(title: &str, body: &str) {
    MessageDialog::new()
        .set_title(title)
        .set_description(body)
        .set_buttons(MessageButtons::Ok)
        .show();
}

/// Explain a missing Screen Recording grant and offer the settings pane.
/// Nothing is recorded until the user turns the switch on and reopens the app.
pub fn permission_dialog(stale: bool) {
    let body = if stale {
        crate::permission::permission_body_after_update()
    } else {
        crate::i18n::t("dialog.permission.body")
    };
    let open = crate::i18n::t("dialog.permission.open");
    let later = crate::i18n::t("dialog.permission.later");
    let answer = MessageDialog::new()
        .set_title(crate::i18n::t("dialog.permission.title"))
        .set_description(body)
        .set_buttons(MessageButtons::OkCancelCustom(open.clone(), later))
        .show();
    let chose_open = matches!(answer, MessageDialogResult::Ok)
        || matches!(answer, MessageDialogResult::Custom(ref label) if label == &open);
    if chose_open {
        crate::permission::open_screen_recording_settings();
    }
}

pub fn delete_latest(app: &AppHandle) {
    if crate::settings_file::load().delete_policy == recorder_core::DeletePolicy::Keep {
        dialog(
            &crate::i18n::t("dialog.delete.title"),
            &crate::i18n::t("dialog.delete.keep"),
        );
        return;
    }
    let Some(path) = store::latest() else {
        dialog(
            &crate::i18n::t("dialog.delete.title"),
            &crate::i18n::t("dialog.delete.none"),
        );
        return;
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "the recording".into());
    let answer = MessageDialog::new()
        .set_title(&crate::i18n::t("dialog.delete.title"))
        .set_description(crate::i18n::fill(
            "dialog.delete.confirm",
            &[
                ("name", &name),
                ("path", &path.display().to_string()),
            ],
        ))
        .set_buttons(MessageButtons::YesNo)
        .show();
    if answer != MessageDialogResult::Yes {
        return;
    }
    match std::fs::remove_file(&path) {
        Ok(()) => {
            store::clear_latest();
            dialog(
                &crate::i18n::t("dialog.delete.title"),
                &crate::i18n::fill("dialog.delete.done", &[("name", &name)]),
            );
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            store::clear_latest();
            dialog(
                &crate::i18n::t("dialog.delete.title"),
                &crate::i18n::t("dialog.delete.gone"),
            );
        }
        Err(err) => dialog(
            &crate::i18n::t("dialog.delete.title"),
            &crate::i18n::fill("dialog.delete.fail", &[("err", &err.to_string())]),
        ),
    }
    refresh_delete(app);
}

pub fn show_main(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title(crate::i18n::t("window.title"))
        .inner_size(980.0, 760.0)
        .min_inner_size(720.0, 560.0)
        .resizable(true)
        .center()
        .focused(true)
        .visible(true);
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        builder = builder.additional_browser_args(WEBVIEW_LOCKDOWN);
    }
    if let Err(err) = builder.build() {
        crate::logutil::log(&format!("about window: {err}"));
        dialog(
            &crate::i18n::t("dialog.about.title"),
            &crate::i18n::t("dialog.about.body"),
        );
    }
}

pub fn allow_exit_and_quit(app: &AppHandle) {
    if let Some(state) = app.try_state::<Shared>() {
        state.allow_exit.store(true, Ordering::SeqCst);
    }
    app.exit(0);
}

pub fn hide_window_keep_running(window: &tauri::Window) {
    let _ = window.hide();
    let mut settings = crate::settings_file::load();
    if settings.tray_hint_seen {
        return;
    }
    settings.tray_hint_seen = true;
    crate::settings_file::save(&settings);
    dialog(
        &crate::i18n::t("dialog.tray.title"),
        &crate::i18n::t("dialog.tray.body"),
    );
}
