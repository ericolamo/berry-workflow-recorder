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
    for (index, rect) in snap.borders.iter().take(LABELS.len() / 4).enumerate() {
        let edges = edge_rects(rect);
        for (edge, (x, y, w, h)) in edges.into_iter().enumerate() {
            let slot = index * 4 + edge;
            if slot < LABELS.len() {
                open_strip(app, LABELS[slot], x, y, w, h);
            }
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

fn open_strip(app: &AppHandle, label: &str, x: i32, y: i32, w: u32, h: u32) {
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
                let _ = window.close();
            }
        },
        Err(err) => crate::logutil::log(&format!("recording border: {err}")),
    }
}
