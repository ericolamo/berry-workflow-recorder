//! Optional thin red frame around each display while recording.
//! The windows ignore clicks. If the OS refuses one, recording continues.

use crate::live::{self, BorderRect};
use crate::model::Phase;
use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl};

const LABELS: [&str; recorder_core::BORDER_SLOT_COUNT] = [
    "border-0", "border-1", "border-2", "border-3", "border-4", "border-5", "border-6", "border-7",
    "border-8", "border-9", "border-10", "border-11", "border-12", "border-13", "border-14",
    "border-15",
];

pub fn sync(app: &AppHandle) {
    let snap = live::read();
    let show = snap.phase == Phase::Recording && snap.border_enabled;
    let mut strips = Vec::new();
    if show {
        for rect in snap.borders.iter().take(LABELS.len() / 4) {
            strips.extend(edge_rects(rect));
        }
    }
    for (index, label) in LABELS.iter().enumerate() {
        if let Some((x, y, w, h)) = strips.get(index).copied() {
            place(app, label, x, y, w, h);
        } else if let Some(window) = app.get_webview_window(label) {
            let _ = window.hide();
        }
    }
}

fn edge_rects(rect: &BorderRect) -> [(i32, i32, u32, u32); 4] {
    let x = rect.x;
    let y = rect.y;
    let w = rect.w.max(8);
    let h = rect.h.max(8);
    let t = 4u32;
    [
        (x, y, w, t),
        (x, y + h as i32 - t as i32, w, t),
        (x, y, t, h),
        (x + w as i32 - t as i32, y, t, h),
    ]
}

fn place(app: &AppHandle, label: &str, x: i32, y: i32, w: u32, h: u32) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.set_position(LogicalPosition::new(f64::from(x), f64::from(y)));
        let _ = window.set_size(LogicalSize::new(f64::from(w.max(2)), f64::from(h.max(2))));
        let _ = window.set_ignore_cursor_events(true);
        let _ = window.show();
        return;
    }
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("border.html".into()))
        .title("Recording")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .position(f64::from(x), f64::from(y))
        .inner_size(f64::from(w.max(2)), f64::from(h.max(2)));
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        builder = builder.additional_browser_args(crate::ui::WEBVIEW_LOCKDOWN);
    }
    match builder.build() {
        Ok(window) => match window.set_ignore_cursor_events(true) {
            Ok(()) => {
                let _ = window.show();
            }
            Err(err) => {
                crate::logutil::log(&format!("recording border click-through: {err}"));
                let _ = window.hide();
            }
        },
        Err(err) => crate::logutil::log(&format!("recording border: {err}")),
    }
}
