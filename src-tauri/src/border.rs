//! Optional thin red frame around each display while recording.
//! The windows ignore clicks. If the OS refuses one, recording continues.

use crate::live::{self, BorderRect};
use crate::model::Phase;
use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, Manager, WebviewUrl};

const LABELS: [&str; recorder_core::BORDER_SLOT_COUNT] = [
    "border-0", "border-1", "border-2", "border-3", "border-4", "border-5", "border-6", "border-7",
    "border-8", "border-9", "border-10", "border-11", "border-12", "border-13", "border-14",
    "border-15",
];

pub fn sync(app: &AppHandle) {
    let snap = live::read();
    let show = snap.phase == Phase::Recording && snap.border_enabled;
    for label in LABELS {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.close();
        }
    }
    if !show {
        return;
    }
    for (index, rect) in snap.borders.iter().take(LABELS.len()).enumerate() {
        open_one(app, LABELS[index], rect);
    }
}

fn open_one(app: &AppHandle, label: &str, rect: &BorderRect) {
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("border.html".into()))
        .title("Recording")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(true)
        .position(f64::from(rect.x), f64::from(rect.y))
        .inner_size(f64::from(rect.w.max(2)), f64::from(rect.h.max(2)));
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        builder = builder.additional_browser_args(crate::ui::WEBVIEW_LOCKDOWN);
    }
    match builder.build() {
        Ok(window) => {
            let _ = window.set_ignore_cursor_events(true);
        }
        Err(err) => crate::logutil::log(&format!("recording border: {err}")),
    }
}
