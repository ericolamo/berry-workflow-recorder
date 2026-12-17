//! In-memory view of the current session. The window polls this. It is not written to disk.

use crate::model::Phase;
use recorder_core::MonitorInput;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct BorderRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub path: Option<PathBuf>,
    pub can_retry: bool,
}

pub struct Live {
    pub phase: Phase,
    pub elapsed: Duration,
    pub stretch: Option<Instant>,
    pub bytes_per_frame: u64,
    pub frame_interval: Duration,
    pub border_enabled: bool,
    pub borders: Vec<BorderRect>,
    pub monitors: Vec<MonitorInput>,
    pub notice: Option<Notice>,
    pub lock_hold: bool,
    pub pace_warning: bool,
    pub generation: u64,
}

impl Live {
    fn idle() -> Self {
        Self {
            phase: Phase::Idle,
            elapsed: Duration::ZERO,
            stretch: None,
            bytes_per_frame: 0,
            frame_interval: Duration::from_secs(1),
            border_enabled: false,
            borders: Vec::new(),
            monitors: Vec::new(),
            notice: None,
            lock_hold: false,
            pace_warning: false,
            generation: 0,
        }
    }

    pub fn elapsed_now(&self) -> Duration {
        self.elapsed.saturating_add(
            self.stretch
                .map(|start| {
                    recorder_core::recorded_slice(start, Instant::now(), recorder_core::RECORDED_GAP)
                })
                .unwrap_or_default(),
        )
    }

    pub fn estimated_bytes(&self) -> u64 {
        if self.bytes_per_frame == 0 {
            return 0;
        }
        let interval = self.frame_interval.as_secs_f64().max(0.05);
        let frames = (self.elapsed_now().as_secs_f64() / interval).round() as u64;
        self.bytes_per_frame.saturating_mul(frames)
    }
}

fn lock() -> std::sync::MutexGuard<'static, Live> {
    static LIVE: OnceLock<Mutex<Live>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(Live::idle()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

pub fn read() -> LiveSnapshot {
    let live = lock();
    LiveSnapshot {
        phase: live.phase,
        elapsed: live.elapsed_now(),
        estimated_bytes: live.estimated_bytes(),
        bytes_per_frame: live.bytes_per_frame,
        frame_interval: live.frame_interval,
        border_enabled: live.border_enabled,
        borders: live.borders.clone(),
        monitors: live.monitors.clone(),
        notice: live.notice.clone(),
        lock_hold: live.lock_hold,
        pace_warning: live.pace_warning,
    }
}

pub fn set_lock_hold(held: bool) {
    lock().lock_hold = held;
}

pub fn set_pace_warning(warning: bool) {
    lock().pace_warning = warning;
}

pub fn set_notice(notice: Option<Notice>) {
    lock().notice = notice;
}

pub fn set_monitors(monitors: Vec<MonitorInput>) {
    lock().monitors = monitors;
}

pub fn set_session(
    phase: Phase,
    elapsed: Duration,
    stretch: Option<Instant>,
    bytes_per_frame: u64,
    frame_interval: Duration,
    border_enabled: bool,
    borders: Vec<BorderRect>,
) {
    let mut live = lock();
    live.phase = phase;
    live.elapsed = elapsed;
    live.stretch = stretch;
    live.bytes_per_frame = bytes_per_frame;
    live.frame_interval = frame_interval;
    live.border_enabled = border_enabled;
    live.borders = borders;
}

pub fn generation() -> u64 {
    lock().generation
}

pub fn begin_generation() -> u64 {
    let mut live = lock();
    live.generation = live.generation.wrapping_add(1);
    live.generation
}

pub fn set_phase(phase: Phase) {
    let mut live = lock();
    live.phase = phase;
    // Phase changes must not clear the session clock. A pause, a new segment,
    // or a tray refresh used to be able to publish Idle and zero the timer
    // while the recording was still running. Only `end_session` does that,
    // and only after the user has stopped.
    if phase != Phase::Recording {
        live.borders.clear();
    }
}

/// The recording is over. This is the only place the displayed time goes
/// back to zero.
pub fn end_session() {
    let mut live = lock();
    live.phase = Phase::Idle;
    live.elapsed = Duration::ZERO;
    live.stretch = None;
    live.bytes_per_frame = 0;
    live.borders.clear();
    live.border_enabled = false;
    live.lock_hold = false;
    live.pace_warning = false;
}

pub struct LiveSnapshot {
    pub phase: Phase,
    pub elapsed: Duration,
    pub estimated_bytes: u64,
    pub bytes_per_frame: u64,
    pub frame_interval: Duration,
    pub border_enabled: bool,
    pub borders: Vec<BorderRect>,
    pub monitors: Vec<MonitorInput>,
    pub notice: Option<Notice>,
    pub lock_hold: bool,
    pub pace_warning: bool,
}
