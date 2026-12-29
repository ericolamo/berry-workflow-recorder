//! Recording worker. The UI thread only sends commands; this thread owns FFmpeg
//! and the capture loop so the menu never blocks on a multi-gigabyte join.

use crate::capture::{all_failed_or_black, Desktop};
use crate::commands;
use crate::live::{self, BorderRect};
use crate::logutil::log;
use crate::model::{Command, Phase};
use crate::paths;
use crate::settings_file;
use crate::ui;
use chrono::Local;
use recorder_core::{
    black_frames_force_refresh, bytes_needed_to_finish, bytes_needed_to_reencode, command,
    concat_args, concat_attempts, concat_pad_script_args, concat_script, decide_recovery,
    deliver_recording, displays_changed, duration_is_acceptable, duration_probe_args,
    encode_segment_args, encoder_fault_ends_session, estimate_8h_bytes, estimate_bytes,
    explicit_resume, fallback_folders, ffmpeg_error_summary, handles_changed, hold_reason,
    keep_waiting_for_encoder, merge_notices, pace_is_behind, stable_long_enough,
    woke_from_long_gap,
    included_inputs, join_batches, join_plan, layout_monitors, list_segment_names,
    mp4_duration_secs, mp4_looks_finalized, normalize_segment_args, pad_filter_graph,
    parse_media_duration, parse_segment_index, quit_should_join, read_manifest, RecordedClock,
    read_published_marker, recording_file, reencode_scale_args, refresh_needed, remove_session_dir,
    render_frame, resolve_ffmpeg, scaled_output, segment_fault, segment_fault_timed, segment_name,
    should_auto_join, unique_session_name, utc_session_id, wall_from_offset, write_manifest,
    write_published_marker, Delivery, EncodeSettings, FolderRole, Fps, PowerFlags,
    FramePixels, JoinPlan, JoinedFile, Layout, Manifest, MonitorRecord, OutputLimits,
    RecoveryAction, RecoveryInput, ResumeChoice, SegmentFault, SegmentNote, SegmentReadability,
    StdPlacement, JOINED_FILE_NAME, JOIN_BATCH, PLACEHOLDER_EDGE, SEGMENT_DURATION,
};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use tauri::AppHandle;

enum Outcome {
    Placed(Delivery),
    Partial {
        delivery: Delivery,
        rejected: Vec<String>,
        session: PathBuf,
    },
    Empty,
    StoppedEarly,
    Failed {
        message: String,
        leftover: Option<PathBuf>,
    },
}

struct SegmentProc {
    child: Child,
    name: String,
    path: PathBuf,
    started: Instant,
}

struct Active {
    desktop: Desktop,
    layout: Layout,
    dir: PathBuf,
    manifest: Manifest,
    next_index: u32,
    segment: Option<SegmentProc>,
    next_frame: Instant,
    frame_interval: Duration,
    encode: EncodeSettings,
    clock: RecordedClock,
    shown_secs: u64,
    bytes_per_frame: u64,
    save_dir: PathBuf,
    filename_pattern: String,
    computer: String,
    border: bool,
    border_rects: Vec<BorderRect>,
    excluded: Vec<String>,
    last_list: Vec<recorder_core::DisplayDesc>,
    resolution: recorder_core::Resolution,
    black_streak: u32,
    rebound_for_black: bool,
    placeholder: bool,
    paused: bool,
    user_paused: bool,
    power: PowerFlags,
    disk_held: bool,
    system_held: bool,
    last_note: Option<Instant>,
    target_width: u32,
    target_height: u32,
    generation: u64,
    pending_since: Option<Instant>,
    frames_sent: u32,
    single_fail: u32,
    last_perm: Instant,
    /// Screen Recording is missing. Resume and wake stay paused until a
    /// preflight and a real test capture both succeed.
    perm_held: bool,
    perm_dialog_shown: bool,
    perm_fail_streak: u32,
    /// Capture returned no frames. Invalid handles during standby look like this.
    empty_grabs: u32,
    /// Set when we paused ourselves (power, capture loss, or a clock jump) and
    /// should open the next segment of this same session.
    capture_held: bool,
    resume_not_before: Option<Instant>,
    last_frame_at: Instant,
    seen_suspend: u64,
    reopen_failures: u32,
}

pub fn run(app: AppHandle, rx: Receiver<Command>) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_inner(&app, rx);
    }));
    if result.is_err() {
        log("recorder thread panicked");
        post(
            &app,
            Note::Info {
                title: crate::i18n::t("dialog.panic.title"),
                body: crate::i18n::t("dialog.panic.body"),
            },
        );
        post(&app, Note::Exit);
    }
}

fn run_inner(app: &AppHandle, rx: Receiver<Command>) {
    let ffmpeg = match locate_ffmpeg() {
        Some(path) => path,
        None => {
            post(
                app,
                Note::Info {
                    title: crate::i18n::t("dialog.encoder.title"),
                    body: crate::i18n::t("dialog.encoder.body"),
                },
            );
            wait_until_quit(app, rx);
            return;
        }
    };
    log(&format!("encoder {}", ffmpeg.display()));
    let mut deferred = recover_all(app, &ffmpeg, &rx, false);

    let mut active: Option<Active> = None;

    loop {
        let command = if let Some(cmd) = deferred.take() {
            Some(cmd)
        } else if active.is_some() {
            let wait = active
                .as_ref()
                .map(|session| {
                    let until_frame = if session.segment.is_some() {
                        session.next_frame.saturating_duration_since(Instant::now())
                    } else {
                        Duration::from_secs(60)
                    };
                    until_frame.min(Duration::from_secs(1))
                })
                .unwrap_or(Duration::from_secs(1));
            match rx.recv_timeout(wait) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };

        match command {
            Some(Command::Start) if active.is_none() => match Active::start(&ffmpeg) {
                Ok(session) => {
                    let phase = if session.paused {
                        Phase::Paused
                    } else {
                        Phase::Recording
                    };
                    session.sync_live(phase);
                    active = Some(session);
                    post(app, Note::Phase(phase));
                }
                Err(message) => post(
                    app,
                    Note::Info {
                        title: crate::i18n::t("dialog.startFail"),
                        body: message,
                    },
                ),
            },
            Some(Command::Pause) => {
                if let Some(session) = active.as_mut() {
                    log("paused: user");
                    session.user_paused = true;
                    session.paused = true;
                    if let Err(message) = session.close_segment() {
                        log(&format!("pause close: {message}"));
                    }
                    session.clock.pause(Instant::now());
                    session.note_shown();
                    session.sync_live(Phase::Paused);
                    post(app, Note::Phase(Phase::Paused));
                }
            }
            Some(Command::Resume) => {
                if let Some(session) = active.as_mut() {
                    if session.perm_held && !session.permission_ready() {
                        log("resume refused: screen recording permission");
                        session.paused = true;
                        session.sync_live(Phase::Paused);
                        post(app, Note::Phase(Phase::Paused));
                        continue;
                    }
                    if session.perm_held {
                        session.perm_held = false;
                        session.perm_dialog_shown = false;
                        session.perm_fail_streak = 0;
                    }
                }
                let decision = active.as_ref().map(|session| {
                    let disk_low = disk_is_low(&session.dir, session.bytes_per_frame);
                    explicit_resume(
                        session.power,
                        crate::displays::observed_power(),
                        session.disk_held,
                        disk_low,
                    )
                });
                let resume_error: Option<(PathBuf, String)> = if let Some(ResumeChoice::StayPaused { power, disk }) = decision {
                    if let Some(session) = active.as_mut() {
                        session.power = power;
                        session.system_held = power.held();
                        log(&format!("resume refused: {}", hold_reason(power)));
                    }
                    post(
                        app,
                        Note::Info {
                            title: crate::i18n::t("status.paused"),
                            body: if disk {
                                crate::i18n::t("dialog.diskLow")
                            } else {
                                crate::i18n::t("status.locked.detail")
                            },
                        },
                    );
                    None
                } else if let Some(session) = active.as_mut() {
                    if let Some(ResumeChoice::Resume { power }) = decision {
                        session.power = power;
                        session.system_held = power.held();
                    }
                    session.disk_held = false;
                    session.user_paused = false;
                    session.capture_held = false;
                    session.resume_not_before = None;
                    session.paused = false;
                    if session.poll_displays(&ffmpeg).unwrap_or(false) {
                        post(app, Note::Live);
                    }
                    if session.paused {
                        None
                    } else if session.segment.is_none() {
                        match session.open_and_write(&ffmpeg) {
                            Ok(()) => {
                                log("resumed: user");
                                session.clock.resume(Instant::now());
                                session.note_shown();
                                session.next_frame = Instant::now() + session.frame_interval;
                                session.last_frame_at = Instant::now();
                                session.sync_live(Phase::Recording);
                                post(app, Note::Phase(Phase::Recording));
                                None
                            }
                            Err(message) => {
                                log(&format!(
                                    "resume open failed ({message}); keeping the session"
                                ));
                                session.paused = true;
                                session.capture_held = true;
                                session.resume_not_before =
                                    Some(Instant::now() + Duration::from_secs(3));
                                let _ = session.close_segment();
                                session.sync_live(Phase::Paused);
                                post(app, Note::Phase(Phase::Paused));
                                post(
                                    app,
                                    Note::Info {
                                        title: crate::i18n::t("status.paused"),
                                        body: message,
                                    },
                                );
                                None
                            }
                        }
                    } else {
                        log("resumed: user");
                        session.clock.resume(Instant::now());
                        session.note_shown();
                        session.last_frame_at = Instant::now();
                        session.sync_live(Phase::Recording);
                        post(app, Note::Phase(Phase::Recording));
                        None
                    }
                } else {
                    None
                };
                let _ = resume_error;
            }
            Some(Command::Stop) => {
                if let Some(mut session) = active.take() {
                    log("stop: user");
                    session.clock.pause(Instant::now());
                    session.note_shown();
                    session.sync_live(Phase::Saving);
                    post(app, Note::Phase(Phase::Saving));
                    if let Err(message) = session.close_segment() {
                        log(&format!("stop close: {message}"));
                    }
                    let dir = session.dir.clone();
                    let save_dir = session.save_dir.clone();
                    let pattern = session.filename_pattern.clone();
                    let computer = session.computer.clone();
                    drop(session);
                    finish_and_report(app, &ffmpeg, &dir, &save_dir, &pattern, &computer, "");
                }
            }
            Some(Command::Recover) if active.is_none() => {
                post(app, Note::Phase(Phase::Saving));
                deferred = recover_all(app, &ffmpeg, &rx, true);
            }
            Some(Command::Border(enabled)) => {
                if let Some(session) = active.as_mut() {
                    session.border = enabled;
                    session.sync_live(session.current_phase());
                    post(app, Note::Live);
                }
            }
            Some(Command::Exclusions(ids)) => {
                if let Some(session) = active.as_mut() {
                    if session.excluded != ids {
                        session.excluded = ids;
                        if let Ok(desktop) = Desktop::open() {
                            if session.paused {
                                let _ = session.install_desktop(desktop);
                            } else {
                                let _ = session.retarget(&ffmpeg, desktop);
                            }
                        }
                    }
                }
            }
            Some(Command::Quit) => {
                log("quit: user");
                if let Some(mut session) = active.take() {
                    session.clock.pause(Instant::now());
                    session.note_shown();
                    session.sync_live(Phase::Saving);
                    post(app, Note::Phase(Phase::Saving));
                    if let Err(message) = session.close_segment() {
                        log(&format!("quit close: {message}"));
                    }
                    let dir = session.dir.clone();
                    let save_dir = session.save_dir.clone();
                    let pattern = session.filename_pattern.clone();
                    let computer = session.computer.clone();
                    drop(session);
                    if quit_should_join(crate::exit_requests()) {
                        finish_and_report(app, &ffmpeg, &dir, &save_dir, &pattern, &computer, "");
                    }
                }
                post(app, Note::Exit);
                break;
            }
            None => {
                let failure = if let Some(session) = active.as_mut() {
                    if session.touch_clock() {
                        let phase = session.current_phase();
                        session.sync_live(phase);
                        post(app, Note::Clock);
                    }
                    if session.last_perm.elapsed() >= Duration::from_secs(5) {
                        session.last_perm = Instant::now();
                        if session.note_permission() {
                            if !session.perm_dialog_shown {
                                session.perm_dialog_shown = true;
                                post(app, Note::Permission);
                            }
                            post(app, Note::Phase(Phase::Paused));
                        }
                    }
                    if disk_is_low(&session.dir, session.bytes_per_frame) && !session.disk_held {
                        session.disk_held = true;
                        session.capture_held = false;
                        session.resume_not_before = None;
                        session.pause_same_session("low disk");
                        post(
                            app,
                            Note::Info {
                                title: crate::i18n::t("status.paused"),
                                body: crate::i18n::t("dialog.diskLow"),
                            },
                        );
                        post(app, Note::Phase(Phase::Paused));
                    }
                    if let Some(flags) = session.take_power_change() {
                        if session.apply_power_flags(flags) {
                            post(app, Note::Phase(Phase::Paused));
                            post(app, Note::Live);
                        }
                    }
                    let suspend_gen = crate::displays::suspend_generation();
                    let suspend_edge = suspend_gen != session.seen_suspend;
                    session.seen_suspend = suspend_gen;
                    let gap = suspend_edge
                        || woke_from_long_gap(
                            session.last_frame_at.elapsed(),
                            session.frame_interval,
                        );
                    if !session.paused
                        && (gap || black_frames_force_refresh(session.empty_grabs))
                    {
                        let reason = if gap {
                            "suspend gap (same session)"
                        } else {
                            "capture failed (same session)"
                        };
                        session.capture_held = true;
                        session.resume_not_before = Some(Instant::now() + Duration::from_secs(2));
                        session.pause_same_session(reason);
                        post(app, Note::Phase(Phase::Paused));
                    }
                    if session.try_resume(&ffmpeg) {
                        post(app, Note::Phase(Phase::Recording));
                        post(app, Note::Live);
                    }
                    let was_paused = session.paused;
                    if !session.paused {
                        match session.poll_displays(&ffmpeg) {
                            Ok(true) => post(app, Note::Live),
                            Ok(false) => {}
                            Err(message) => log(&format!("displays: {message}")),
                        }
                    }
                    if !was_paused && session.paused {
                        post(app, Note::Phase(Phase::Paused));
                    }
                    if !session.paused && session.segment.is_none() {
                        session.capture_held = true;
                        session.resume_not_before = Some(Instant::now() + Duration::from_secs(1));
                        session.pause_same_session("encoder is not running (same session)");
                        post(app, Note::Phase(Phase::Paused));
                    }
                    if session.paused || session.segment.is_none() || Instant::now() < session.next_frame
                    {
                        None
                    } else {
                        match session.write_frame() {
                            Err(message) => {
                                let ends = encoder_fault_ends_session(
                                    session.power.held() || session.capture_held,
                                    session.empty_grabs > 0,
                                    gap,
                                );
                                log(&format!("frame: {message}"));
                                let _ = session.close_segment();
                                if ends {
                                    log(&format!("auto-stop: {message}"));
                                    Some((
                                        session.dir.clone(),
                                        format!(
                                            "{}\n\n{message}",
                                            crate::i18n::t("encoder.stopped")
                                        ),
                                    ))
                                } else {
                                    session.capture_held = true;
                                    session.resume_not_before =
                                        Some(Instant::now() + Duration::from_secs(3));
                                    session.pause_same_session(&format!(
                                        "encoder interrupted ({message})"
                                    ));
                                    post(app, Note::Phase(Phase::Paused));
                                    None
                                }
                            }
                            Ok(())
                                if session.segment.as_ref().is_some_and(|segment| {
                                    segment.started.elapsed() >= SEGMENT_DURATION
                                }) =>
                            {
                                if let Err(message) = session.close_segment() {
                                    log(&format!("rotate close: {message}"));
                                }
                                if let Err(message) = session.open_and_write(&ffmpeg) {
                                    let ends = encoder_fault_ends_session(
                                        session.power.held() || session.capture_held,
                                        session.empty_grabs > 0,
                                        gap,
                                    );
                                    if ends {
                                        log(&format!("auto-stop: {message}"));
                                        Some((session.dir.clone(), message))
                                    } else {
                                        session.capture_held = true;
                                        session.resume_not_before =
                                            Some(Instant::now() + Duration::from_secs(3));
                                        session.pause_same_session(&format!(
                                            "could not open the next segment ({message})"
                                        ));
                                        post(app, Note::Phase(Phase::Paused));
                                        None
                                    }
                                } else {
                                    session.next_frame = Instant::now() + session.frame_interval;
                                    None
                                }
                            }
                            Ok(()) => {
                                session.next_frame += session.frame_interval;
                                if session.next_frame < Instant::now() {
                                    session.next_frame = Instant::now() + session.frame_interval;
                                }
                                None
                            }
                        }
                    }
                } else {
                    None
                };
                if let Some((dir, message)) = failure {
                    let (save_dir, pattern, computer) = active
                        .as_ref()
                        .map(|session| {
                            (
                                session.save_dir.clone(),
                                session.filename_pattern.clone(),
                                session.computer.clone(),
                            )
                        })
                        .unwrap_or_else(current_target);
                    active = None;
                    finish_and_report(app, &ffmpeg, &dir, &save_dir, &pattern, &computer, &message);
                }
            }
            _ => {}
        }
    }
}

fn wait_until_quit(app: &AppHandle, rx: Receiver<Command>) {
    while let Ok(command) = rx.recv() {
        if matches!(command, Command::Quit) {
            post(app, Note::Exit);
            break;
        }
        post(
            app,
            Note::Info {
                title: crate::i18n::t("dialog.encoder.title"),
                body: crate::i18n::t("dialog.encoder.short"),
            },
        );
    }
}

fn locate_ffmpeg() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries");
    let explicit = std::env::var_os("FFMPEG_PATH").map(PathBuf::from);
    resolve_ffmpeg(
        &exe,
        env!("RECORDER_TARGET_TRIPLE"),
        Some(&dev),
        explicit.as_deref(),
    )
}

fn current_target() -> (PathBuf, String, String) {
    commands::recording_target()
}

fn finish_and_report(
    app: &AppHandle,
    ffmpeg: &Path,
    dir: &Path,
    save_dir: &Path,
    pattern: &str,
    computer: &str,
    prefix: &str,
) {
    match finish_directory(ffmpeg, dir, save_dir, pattern, computer) {
        Outcome::Placed(delivery) => announce(app, delivery, save_dir, prefix),
        Outcome::Partial {
            delivery,
            rejected,
            session,
        } => {
            let note = crate::i18n::fill(
                "join.leftOut",
                &[
                    ("names", &rejected.join(", ")),
                    ("path", &session.display().to_string()),
                ],
            );
            let prefix = if prefix.is_empty() {
                note
            } else {
                format!("{prefix}\n\n{note}")
            };
            announce(app, delivery, save_dir, &prefix);
        }
        Outcome::StoppedEarly => {}
        Outcome::Empty => {
            let body = if prefix.is_empty() {
                crate::i18n::t("dialog.nothing.body")
            } else {
                format!("{prefix}\n\n{}", crate::i18n::t("dialog.nothing.body"))
            };
            post(
                app,
                Note::Finished {
                    path: None,
                    title: crate::i18n::t("dialog.nothing.title"),
                    body,
                    can_retry: false,
                },
            );
        }
        Outcome::Failed { message, leftover } => {
            let body = if prefix.is_empty() {
                message
            } else {
                format!("{prefix}\n\n{message}")
            };
            post(
                app,
                Note::Finished {
                    path: leftover.clone(),
                    title: crate::i18n::t("dialog.saveFail.title"),
                    body,
                    can_retry: leftover.is_some(),
                },
            );
        }
    }
}

fn translated_delivery(delivery: &Delivery, chosen: &Path) -> (String, String) {
    let path = delivery.path.display().to_string();
    let chosen = chosen.display().to_string();
    let protection = if delivery.refused.is_empty() {
        String::new()
    } else {
        format!("\n\n{}", crate::i18n::t("dialog.protection"))
    };
    match delivery.role {
        Some(FolderRole::Chosen) => (
            crate::i18n::t("dialog.saved.title"),
            crate::i18n::fill("dialog.saved.body", &[("path", &path)]),
        ),
        Some(_) => (
            crate::i18n::t("dialog.savedOther.title"),
            format!(
                "{}{protection}",
                crate::i18n::fill(
                    "dialog.savedOther.body",
                    &[("chosen", &chosen), ("path", &path)]
                )
            ),
        ),
        None => (
            crate::i18n::t("dialog.savedApp.title"),
            format!(
                "{}{protection}",
                crate::i18n::fill(
                    "dialog.savedApp.body",
                    &[("chosen", &chosen), ("path", &path)]
                )
            ),
        ),
    }
}

fn announce(app: &AppHandle, delivery: Delivery, chosen: &Path, prefix: &str) {
    let (title, mut body) = translated_delivery(&delivery, chosen);
    if !prefix.is_empty() {
        body = format!("{prefix}\n\n{body}");
    }
    let kept = delivery.kept_in_session();
    post(
        app,
        Note::Finished {
            path: Some(delivery.path),
            title,
            body,
            can_retry: kept,
        },
    );
}

fn recover_all(
    app: &AppHandle,
    ffmpeg: &Path,
    rx: &Receiver<Command>,
    manual: bool,
) -> Option<Command> {
    let root = paths::sessions_dir();
    let Ok(entries) = fs::read_dir(&root) else {
        return None;
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| !name.starts_with("kept-"))
                .unwrap_or(false)
        })
        .collect();
    dirs.sort();
    prune_old_scraps(&root);
    if dirs.is_empty() {
        return None;
    }
    post(app, Note::Phase(Phase::Saving));
    let mut saved = Vec::new();
    let mut leftover = Vec::new();
    let mut deferred = None;
    for dir in dirs {
        if !should_auto_join(dir.join("auto-join.txt").is_file(), manual) {
            leftover.push(dir.display().to_string());
            continue;
        }
        if manual {
            let _ = fs::remove_file(dir.join("auto-join.txt"));
        }
        if deferred.is_none() {
            if let Ok(cmd) = rx.try_recv() {
                deferred = Some(cmd);
                leftover.push(dir.display().to_string());
                continue;
            }
        } else {
            leftover.push(dir.display().to_string());
            continue;
        }
        let (save_dir, pattern, computer) = current_target();
        match finish_directory(ffmpeg, &dir, &save_dir, &pattern, &computer) {
            Outcome::Placed(delivery) => saved.push(delivery.path.display().to_string()),
            Outcome::Partial {
                delivery,
                rejected,
                session,
            } => {
                saved.push(delivery.path.display().to_string());
                leftover.push(format!(
                    "{} ({})",
                    session.display(),
                    rejected.join(", ")
                ));
            }
            Outcome::Empty | Outcome::StoppedEarly => {}
            Outcome::Failed { .. } => {
                let _ = fs::write(dir.join("auto-join.txt"), b"1");
                leftover.push(dir.display().to_string());
            }
        }
    }
    let report = merge_notices(&saved, &leftover);
    if report.saved.is_empty() && report.leftover.is_empty() {
        post(app, Note::Phase(Phase::Idle));
        return deferred;
    }
    let mut lines = Vec::new();
    for path in &report.saved {
        lines.push(crate::i18n::fill("dialog.recover.saved", &[("path", path)]));
    }
    for path in &report.leftover {
        lines.push(crate::i18n::fill("dialog.recover.left", &[("path", path)]));
    }
    post(
        app,
        Note::Finished {
            path: report.saved.first().map(PathBuf::from),
            title: crate::i18n::t("dialog.recover.title"),
            body: lines.join("\n"),
            can_retry: !report.leftover.is_empty(),
        },
    );
    deferred
}

fn finish_directory(
    ffmpeg: &Path,
    dir: &Path,
    save_dir: &Path,
    pattern: &str,
    computer: &str,
) -> Outcome {
    let marker = read_published_marker(dir).ok().flatten();
    let published_dest_exists = marker.as_ref().map(|path| path.is_file());
    let joined_path = dir.join(JOINED_FILE_NAME);
    let joined_present = joined_path.is_file();
    let names = segment_names(dir);
    let open_ms = open_ms_by_name(dir);
    let segments: Vec<SegmentReadability> = names
        .iter()
        .map(|name| SegmentReadability {
            name: name.clone(),
            readable: {
                let path = dir.join(name);
                let (open_ms, opened_unix_ms) = open_ms
                    .get(name)
                    .copied()
                    .unwrap_or((0, 0));
                segment_fault_timed(&path, open_ms, opened_unix_ms, file_mtime_ms(&path)).is_none()
            },
        })
        .collect();
    let readable: Vec<String> = segments
        .iter()
        .filter(|segment| segment.readable)
        .map(|segment| segment.name.clone())
        .collect();
    let input = RecoveryInput {
        published_dest_exists,
        joined: JoinedFile {
            present: joined_present,
            readable: joined_present && mp4_looks_finalized(&joined_path),
        },
        segments,
    };
    match decide_recovery(&input) {
        RecoveryAction::DiscardSession => {
            if names.iter().any(|name| dir.join(name).is_file()) {
                Outcome::Failed {
                    message: crate::i18n::fill(
                        "join.kept",
                        &[("path", &dir.display().to_string())],
                    ),
                    leftover: Some(dir.to_path_buf()),
                }
            } else {
                let _ = remove_session_dir(dir);
                Outcome::Empty
            }
        }
        RecoveryAction::ReconcilePublished => {
            reconcile_published(dir);
            Outcome::Empty
        }
        RecoveryAction::PublishJoined => {
            if joined_duration_ok(ffmpeg, dir, &readable) {
                publish(dir, save_dir, pattern, computer, &readable)
            } else {
                let _ = fs::remove_file(&joined_path);
                if joined_path.is_file() {
                    Outcome::Failed {
                        message: crate::i18n::fill(
                            "join.failed",
                            &[("detail", &crate::i18n::t("join.checkout"))],
                        ),
                        leftover: Some(dir.to_path_buf()),
                    }
                } else {
                    finish_directory(ffmpeg, dir, save_dir, pattern, computer)
                }
            }
        }
        RecoveryAction::Concat(names) => {
            let mut last_error = crate::i18n::fill(
                "join.failed",
                &[("detail", &crate::i18n::t("join.none"))],
            );
            if crate::exit_requests() >= 2 {
                return Outcome::StoppedEarly;
            }
            for attempt in concat_attempts(&names) {
                match concat_segments(ffmpeg, dir, &attempt) {
                    Ok(report) => {
                        let outcome = publish(dir, save_dir, pattern, computer, &report.included);
                        if report.rejected.is_empty() {
                            return outcome;
                        }
                        let _ = fs::write(dir.join("auto-join.txt"), b"1");
                        return match outcome {
                            Outcome::Placed(delivery) => Outcome::Partial {
                                delivery,
                                rejected: report.rejected,
                                session: dir.to_path_buf(),
                            },
                            other => other,
                        };
                    }
                    Err(err) if err == RUSHED => return Outcome::StoppedEarly,
                    Err(err) => last_error = err,
                }
            }
            Outcome::Failed {
                message: format!(
                    "{last_error}\n\n{}",
                    crate::i18n::fill("join.kept", &[("path", &dir.display().to_string())])
                ),
                leftover: Some(dir.to_path_buf()),
            }
        }
    }
}

const RUSHED: &str = "fast-exit";

struct JoinReport {
    included: Vec<String>,
    rejected: Vec<String>,
}

fn concat_segments(ffmpeg: &Path, dir: &Path, names: &[String]) -> Result<JoinReport, String> {
    let joined = dir.join(JOINED_FILE_NAME);
    let segment_bytes: u64 = names.iter().filter_map(|name| fs::metadata(dir.join(name)).ok()).map(|meta| meta.len()).sum();
    let needed = bytes_needed_to_finish(segment_bytes);
    if let Some(message) = refuse_if_disk_low(dir, needed) {
        return Err(message);
    }
    let _ = fs::remove_file(&joined);
    let mut rejected = Vec::new();
    let mut usable = Vec::new();
    for name in names {
        let path = dir.join(name);
        if let Some(fault) = segment_fault(&path) {
            log(&format!("keeping {name}: {}", fault_label(fault)));
            rejected.push(name.clone());
            continue;
        }
        usable.push(name.clone());
    }
    if usable.is_empty() {
        return Err(crate::i18n::fill(
            "join.failed",
            &[("detail", &crate::i18n::t("join.none"))],
        ));
    }
    let sizes = segment_output_sizes(dir, &usable);
    let dims: Vec<(u32, u32)> = sizes.iter().map(|(_, w, h)| (*w, *h)).collect();
    let durations: Vec<f64> = usable
        .iter()
        .filter_map(|name| media_duration(ffmpeg, &dir.join(name)))
        .collect();
    let settings = EncodeSettings::production();
    let mut errors = Vec::new();
    if matches!(join_plan(&dims), JoinPlan::Copy) {
            match copy_concat(ffmpeg, dir, &usable, &joined) {
            Ok(()) => {
                accept_join(ffmpeg, &joined, &durations)?;
                return Ok(JoinReport {
                    included: usable,
                    rejected,
                });
            }
            Err(err) => errors.push(err),
        }
        if crate::exit_requests() >= 2 {
            return Err(RUSHED.to_string());
        }
        let (width, height) = dims.first().copied().unwrap_or((2, 2));
        let paths: Vec<PathBuf> = usable.iter().map(|name| dir.join(name)).collect();
        if let Some(message) = refuse_if_disk_low(dir, bytes_needed_to_reencode(segment_bytes)) {
            return Err(message);
        }
        match reencode_then_copy(ffmpeg, dir, &paths, &joined, width, height, &settings) {
            Ok(included) => {
                let dropped: Vec<String> = usable
                    .iter()
                    .filter(|name| !included.iter().any(|kept| kept == *name))
                    .cloned()
                    .collect();
                rejected.extend(dropped);
                let kept_durations: Vec<f64> = included
                    .iter()
                    .filter_map(|name| media_duration(ffmpeg, &dir.join(name)))
                    .collect();
                accept_join(ffmpeg, &joined, &kept_durations)?;
                return Ok(JoinReport {
                    included,
                    rejected,
                });
            }
            Err(err) => errors.push(err),
        }
    }
    if let JoinPlan::Pad { width, height } = join_plan(&dims) {
        if crate::exit_requests() >= 2 {
            return Err(RUSHED.to_string());
        }
        log(&format!("joining {} segments onto a {width}x{height} canvas", usable.len()));
        let paths: Vec<PathBuf> = usable.iter().map(|name| dir.join(name)).collect();
        if let Some(message) = refuse_if_disk_low(dir, bytes_needed_to_reencode(segment_bytes)) {
            return Err(message);
        }
        match pad_concat(ffmpeg, dir, &paths, &joined, width, height, &settings) {
            Ok(()) => {
                accept_join(ffmpeg, &joined, &durations)?;
                return Ok(JoinReport {
                    included: usable,
                    rejected,
                });
            }
            Err(err) => errors.push(err),
        }
        if crate::exit_requests() >= 2 {
            return Err(RUSHED.to_string());
        }
        log("full graph failed; joining in batches");
        match batch_concat(ffmpeg, dir, &paths, &joined, width, height, &settings) {
            Ok(()) => {
                accept_join(ffmpeg, &joined, &durations)?;
                return Ok(JoinReport {
                    included: usable,
                    rejected,
                });
            }
            Err(err) => errors.push(err),
        }
        log("batch join failed; re-encoding each piece");
        match normalize_concat(ffmpeg, dir, &paths, &joined, width, height, &settings) {
            Ok(included) => {
                let dropped: Vec<String> = usable
                    .iter()
                    .filter(|name| !included.iter().any(|kept| kept == *name))
                    .cloned()
                    .collect();
                rejected.extend(dropped);
                let kept_durations: Vec<f64> = included
                    .iter()
                    .filter_map(|name| media_duration(ffmpeg, &dir.join(name)))
                    .collect();
                accept_join(ffmpeg, &joined, &kept_durations)?;
                return Ok(JoinReport {
                    included,
                    rejected,
                });
            }
            Err(err) => errors.push(err),
        }
    }
    let _ = fs::remove_file(&joined);
    Err(errors.pop().unwrap_or_else(|| {
        crate::i18n::fill("join.failed", &[("detail", &crate::i18n::t("join.none"))])
    }))
}

fn fault_label(fault: SegmentFault) -> &'static str {
    match fault {
        SegmentFault::Missing => "missing",
        SegmentFault::Empty => "empty",
        SegmentFault::Unfinished => "unfinished",
        SegmentFault::NoVideo => "no video",
    }
}

fn accept_join(ffmpeg: &Path, joined: &Path, durations: &[f64]) -> Result<(), String> {
    let output = media_duration(ffmpeg, joined).unwrap_or(0.0);
    if mp4_looks_finalized(joined) && duration_is_acceptable(output, durations) {
        return Ok(());
    }
    let _ = fs::remove_file(joined);
    Err(crate::i18n::fill(
        "join.failed",
        &[(
            "detail",
            &crate::i18n::fill("join.mismatch", &[("seconds", &format!("{output:.1}"))]),
        )],
    ))
}

fn joined_duration_ok(ffmpeg: &Path, dir: &Path, names: &[String]) -> bool {
    let joined = dir.join(JOINED_FILE_NAME);
    if !mp4_looks_finalized(&joined) {
        return false;
    }
    let output = media_duration(ffmpeg, &joined).unwrap_or(0.0);
    let parts: Vec<f64> = names
        .iter()
        .filter(|name| segment_fault(&dir.join(name)).is_none())
        .filter_map(|name| media_duration(ffmpeg, &dir.join(name)))
        .collect();
    duration_is_acceptable(output, &parts)
}

fn copy_concat(ffmpeg: &Path, dir: &Path, names: &[String], joined: &Path) -> Result<(), String> {
    let script = concat_script(names).map_err(|err| err.to_string())?;
    let list = dir.join("concat.txt");
    fs::write(&list, script).map_err(|err| err.to_string())?;
    run_ffmpeg(ffmpeg, &concat_args(&list, joined))?;
    if mp4_looks_finalized(joined) {
        Ok(())
    } else {
        Err(crate::i18n::fill(
            "join.failed",
            &[("detail", &crate::i18n::t("join.copy"))],
        ))
    }
}

fn pad_concat(
    ffmpeg: &Path,
    dir: &Path,
    inputs: &[PathBuf],
    joined: &Path,
    width: u32,
    height: u32,
    settings: &EncodeSettings,
) -> Result<(), String> {
    let script_path = dir.join("filter-graph.txt");
    fs::write(&script_path, pad_filter_graph(inputs.len(), width, height))
        .map_err(|err| err.to_string())?;
    let args = concat_pad_script_args(&script_path, inputs, joined, settings);
    run_ffmpeg(ffmpeg, &args)?;
    if mp4_looks_finalized(joined) {
        Ok(())
    } else {
        Err(crate::i18n::fill(
            "join.failed",
            &[("detail", &crate::i18n::t("join.pad"))],
        ))
    }
}

fn batch_concat(
    ffmpeg: &Path,
    dir: &Path,
    inputs: &[PathBuf],
    joined: &Path,
    width: u32,
    height: u32,
    settings: &EncodeSettings,
) -> Result<(), String> {
    let batches = join_batches(inputs, JOIN_BATCH);
    if batches.len() <= 1 {
        return Err(crate::i18n::fill(
            "join.failed",
            &[("detail", &crate::i18n::t("join.batch"))],
        ));
    }
    let mut parts = Vec::new();
    for (index, batch) in batches.iter().enumerate() {
        let part = dir.join(format!("batch-{index:02}.mp4"));
        let _ = fs::remove_file(&part);
        pad_concat(ffmpeg, dir, batch, &part, width, height, settings)?;
        parts.push(part);
    }
    let names: Vec<String> = parts
        .iter()
        .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
        .collect();
    copy_concat(ffmpeg, dir, &names, joined)
}

fn reencode_then_copy(
    ffmpeg: &Path,
    dir: &Path,
    inputs: &[PathBuf],
    joined: &Path,
    width: u32,
    height: u32,
    settings: &EncodeSettings,
) -> Result<Vec<String>, String> {
    let mut encoded = Vec::new();
    let mut included = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        if crate::exit_requests() >= 2 {
            return Err(RUSHED.to_string());
        }
        let name = format!("same-{index:04}.mp4");
        let output = dir.join(&name);
        let _ = fs::remove_file(&output);
        match run_ffmpeg(
            ffmpeg,
            &reencode_scale_args(input, &output, width, height, settings),
        ) {
            Ok(()) if mp4_looks_finalized(&output) => {
                encoded.push(name);
                if let Some(source) = input.file_name() {
                    included.push(source.to_string_lossy().into_owned());
                }
            }
            _ => log(&format!(
                "keeping a piece that did not re-encode: {}",
                input.display()
            )),
        }
    }
    if encoded.is_empty() {
        return Err(crate::i18n::fill(
            "join.failed",
            &[("detail", &crate::i18n::t("join.none"))],
        ));
    }
    copy_concat(ffmpeg, dir, &encoded, joined)?;
    Ok(included)
}

fn normalize_concat(
    ffmpeg: &Path,
    dir: &Path,
    inputs: &[PathBuf],
    joined: &Path,
    width: u32,
    height: u32,
    settings: &EncodeSettings,
) -> Result<Vec<String>, String> {
    let mut encoded = Vec::new();
    let mut included = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        if crate::exit_requests() >= 2 {
            return Err(RUSHED.to_string());
        }
        let name = format!("norm-{index:04}.mp4");
        let output = dir.join(&name);
        let _ = fs::remove_file(&output);
        match run_ffmpeg(
            ffmpeg,
            &normalize_segment_args(input, &output, width, height, settings),
        ) {
            Ok(()) if mp4_looks_finalized(&output) => {
                encoded.push(name);
                if let Some(source) = input.file_name() {
                    included.push(source.to_string_lossy().into_owned());
                }
            }
            Ok(()) | Err(_) => log(&format!(
                "keeping a piece that did not normalize: {}",
                input.display()
            )),
        }
    }
    if encoded.is_empty() {
        return Err(crate::i18n::fill(
            "join.failed",
            &[("detail", &crate::i18n::t("join.none"))],
        ));
    }
    copy_concat(ffmpeg, dir, &encoded, joined)?;
    Ok(included)
}

fn media_duration(ffmpeg: &Path, path: &Path) -> Option<f64> {
    if let Some(secs) = mp4_duration_secs(path) {
        if secs > 0.0 {
            return Some(secs);
        }
    }
    let output = command(ffmpeg)
        .args(duration_probe_args(path))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    parse_media_duration(&String::from_utf8_lossy(&output.stderr))
}

fn run_ffmpeg(ffmpeg: &Path, args: &[String]) -> Result<(), String> {
    let mut child_cmd = command(ffmpeg);
    child_cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let child = child_cmd
        .spawn()
        .map_err(|err| crate::i18n::fill("encoder.run", &[("error", &err.to_string())]))?;
    let pid = child.id();
    crate::instance::track_child(pid);
    let output = child
        .wait_with_output()
        .map_err(|err| crate::i18n::fill("encoder.run", &[("error", &err.to_string())]))?;
    crate::instance::forget_child(pid);
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(crate::i18n::fill(
        "join.failed",
        &[("detail", &ffmpeg_error_summary(&stderr))],
    ))
}

fn format_gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn publish(
    dir: &Path,
    save_dir: &Path,
    pattern: &str,
    computer: &str,
    included: &[String],
) -> Outcome {
    let joined = dir.join(JOINED_FILE_NAME);
    let manifest = read_manifest(&dir.join("manifest.json")).ok();
    let when = manifest
        .as_ref()
        .filter(|item| item.started_unix_ms > 0)
        .map(|item| wall_from_offset(item.started_unix_ms as i64, item.utc_offset_secs))
        .unwrap_or_else(|| Local::now().naive_local());
    let folders = fallback_folders(
        save_dir.to_path_buf(),
        mac_fallback_videos(),
        paths::documents_dir(),
    );
    for folder in &folders {
        log(&format!("save candidate {}", folder.path.display()));
    }
    let mut io = StdPlacement;
    match deliver_recording(
        &joined,
        &folders,
        |folder| {
            recording_file(folder, pattern, when, computer, |path| path.exists())
                .map_err(|err| crate::i18n::t(err.code))
        },
        &mut io,
    ) {
        Ok(delivery) => {
            if delivery.role.is_some() {
                if let Err(err) = write_published_marker(dir, &delivery.path) {
                    log(&format!("published marker: {err}"));
                }
                release_published_segments(dir, included);
            } else {
                log(&format!(
                    "save refused; recording remains at {}",
                    delivery.path.display()
                ));
            }
            Outcome::Placed(delivery)
        }
        Err(message) => Outcome::Failed {
            message: crate::i18n::fill(
                "dialog.nameFail",
                &[
                    ("message", &message),
                    ("path", &joined.display().to_string()),
                ],
            ),
            leftover: if joined.is_file() { Some(joined) } else { None },
        },
    }
}

fn segment_output_sizes(dir: &Path, names: &[String]) -> Vec<(String, u32, u32)> {
    let manifest = read_manifest(&dir.join("manifest.json")).ok();
    names
        .iter()
        .map(|name| {
            if let Some(note) = manifest
                .as_ref()
                .and_then(|manifest| manifest.segments.iter().find(|note| note.name == *name))
            {
                return (name.clone(), note.output_width, note.output_height);
            }
            let fallback = manifest.as_ref().map(|manifest| {
                (manifest.output_width.max(2), manifest.output_height.max(2))
            });
            let (width, height) = fallback.unwrap_or((2, 2));
            (name.clone(), width, height)
        })
        .collect()
}

fn segment_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let names = entries.filter_map(|entry| {
        entry
            .ok()
            .and_then(|entry| entry.file_name().into_string().ok())
    });
    list_segment_names(names)
}

impl Active {
    fn start(ffmpeg: &Path) -> Result<Self, String> {
        let settings = settings_file::load();
        let mut desktop = Desktop::open()?;
        if desktop.descriptions().is_empty() {
            return Err(crate::i18n::t("dialog.noDisplays"));
        }
        live::set_monitors(included_inputs(desktop.descriptions(), &[]));
        desktop.exclude(&settings.excluded_monitors);
        if desktop.inputs().is_empty() {
            return Err(crate::i18n::t("dialog.excluded"));
        }
        let mut layout = layout_monitors(
            desktop.inputs(),
            OutputLimits {
                max_width: 16_384,
                max_height: 16_384,
            },
        )
        .map_err(|err| err.to_string())?;
        let (output_w, output_h) = scaled_output(
            layout.canvas_width,
            layout.canvas_height,
            settings.resolution,
        );
        layout.output_width = output_w;
        layout.output_height = output_h;
        let target_width = output_w;
        let target_height = output_h;
        let needed = bytes_needed_to_finish(estimate_8h_bytes(
            settings.fps,
            settings.resolution,
            layout.canvas_width,
            layout.canvas_height,
        ));
        if let Some(free) = crate::disk::free_bytes(&paths::sessions_dir()) {
            if free < needed {
                return Err(crate::i18n::fill(
                    "dialog.disk.body",
                    &[
                        ("folder", &paths::sessions_dir().display().to_string()),
                        ("gb", &format_gb(needed)),
                    ],
                ));
            }
        }
        for monitor in &layout.monitors {
            log(&format!(
                "display {} at {},{} {}x{}",
                monitor.id, monitor.canvas_x, monitor.canvas_y, monitor.width, monitor.height
            ));
        }
        log(&format!(
            "canvas {}x{} encoded {}x{} at {}",
            layout.canvas_width,
            layout.canvas_height,
            layout.output_width,
            layout.output_height,
            settings.fps.framerate_token()
        ));
        let now = Local::now();
        let unix_ms = now.timestamp_millis();
        let offset = now.offset().local_minus_utc();
        let when = now.naive_local();
        let root = paths::sessions_dir();
        fs::create_dir_all(&root).map_err(|err| err.to_string())?;
        let id = unique_session_name(&utc_session_id(unix_ms), |name| root.join(name).exists());
        let dir = root.join(&id);
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let manifest = Manifest {
            version: 1,
            id: id.clone(),
            started_local: when.format("%Y-%m-%d %H:%M:%S").to_string(),
            canvas_width: layout.canvas_width,
            canvas_height: layout.canvas_height,
            output_width: layout.output_width,
            output_height: layout.output_height,
            monitors: layout
                .monitors
                .iter()
                .map(|monitor| MonitorRecord {
                    id: monitor.id.clone(),
                    canvas_x: monitor.canvas_x,
                    canvas_y: monitor.canvas_y,
                    width: monitor.width,
                    height: monitor.height,
                })
                .collect(),
            completed_segments: Vec::new(),
            segments: Vec::new(),
            started_unix_ms: u64::try_from(unix_ms).unwrap_or(0),
            utc_offset_secs: offset,
        };
        write_manifest(&dir.join("manifest.json"), &manifest).map_err(|err| err.to_string())?;
        let frame_interval = Duration::from_secs_f64(settings.fps.interval_secs());
        let bytes_per_frame = estimate_bytes(
            Fps::One,
            settings.resolution,
            layout.canvas_width,
            layout.canvas_height,
            Duration::from_secs(1),
        );
        let border_rects = border_rects_for(desktop.inputs());
        let last_list = Desktop::list().unwrap_or_else(|_| desktop.descriptions().to_vec());
        let mut session = Self {
            desktop,
            layout,
            dir,
            manifest,
            next_index: 1,
            segment: None,
            next_frame: Instant::now(),
            frame_interval,
            encode: EncodeSettings::with_framerate(settings.fps.framerate_token()),
            clock: RecordedClock::new(),
            shown_secs: u64::MAX,
            bytes_per_frame,
            save_dir: commands::resolved_folder(&settings),
            filename_pattern: settings.filename_pattern,
            computer: commands::computer_name(),
            border: settings.recording_border,
            border_rects,
            excluded: settings.excluded_monitors.clone(),
            last_list,
            resolution: settings.resolution,
            black_streak: 0,
            rebound_for_black: false,
            placeholder: false,
            paused: false,
            user_paused: false,
            power: crate::displays::power_flags(),
            disk_held: false,
            system_held: false,
            last_note: None,
            target_width,
            target_height,
            generation: live::begin_generation(),
            pending_since: None,
            frames_sent: 0,
            single_fail: 0,
            last_perm: Instant::now(),
            perm_held: false,
            perm_dialog_shown: false,
            perm_fail_streak: 0,
            empty_grabs: 0,
            capture_held: false,
            resume_not_before: None,
            last_frame_at: Instant::now(),
            seen_suspend: crate::displays::suspend_generation(),
            reopen_failures: 0,
        };
        if session.power.held() {
            session.system_held = true;
            session.paused = true;
        } else {
            session.open_and_write(ffmpeg)?;
            session.clock.resume(Instant::now());
            session.next_frame = Instant::now() + session.frame_interval;
        }
        Ok(session)
    }

    fn note_shown(&mut self) {
        self.shown_secs = self.clock.read(Instant::now()).as_secs();
    }

    /// Sample the recorded clock. A sleep-sized jump is ignored, and the bank
    /// already stored is kept, so the window cannot fall back to zero.
    fn touch_clock(&mut self) -> bool {
        self.clock.bank(Instant::now());
        let shown = self.clock.read(Instant::now()).as_secs();
        if shown == self.shown_secs {
            return false;
        }
        self.shown_secs = shown;
        true
    }

    fn sync_live(&self, phase: Phase) {
        #[cfg(target_os = "macos")]
        crate::nap::set_recording(matches!(phase, Phase::Recording));
        live::set_session(
            phase,
            self.clock.banked(),
            self.clock.running_since(),
            self.bytes_per_frame,
            self.frame_interval,
            self.border,
            self.border_rects.clone(),
        );
    }

    fn open_and_write(&mut self, ffmpeg: &Path) -> Result<(), String> {
        self.open_segment(ffmpeg)?;
        self.write_frame()?;
        Ok(())
    }

    fn open_segment(&mut self, ffmpeg: &Path) -> Result<(), String> {
        let name = segment_name(self.next_index);
        self.next_index = self.next_index.saturating_add(1);
        let path = self.dir.join(&name);
        let raw = native_layout(&self.layout);
        let args = encode_segment_args(
            raw.canvas_width,
            raw.canvas_height,
            self.layout.output_width,
            self.layout.output_height,
            &path,
            &self.encode,
        );
        let stderr_path = self.dir.join(format!("{name}.log"));
        let stderr = File::create(&stderr_path).map_err(|err| err.to_string())?;
        let child = command(ffmpeg)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|err| {
                format!("{}\n\n{err}", crate::i18n::t("encoder.start"))
            })?;
        crate::instance::track_child(child.id());
        self.upsert_note(&name, 0, unix_ms());
        self.segment = Some(SegmentProc {
            child,
            name,
            path,
            started: Instant::now(),
        });
        Ok(())
    }

    fn poll_displays(&mut self, ffmpeg: &Path) -> Result<bool, String> {
        if self.paused || self.power.held() {
            return Ok(false);
        }
        let _ = crate::displays::take_dirty();
        let Ok(observed) = Desktop::list() else {
            return Ok(false);
        };
        let current = self.last_list.clone();
        let topology = displays_changed(&current, &observed);
        let handles = handles_changed(&current, &observed);
        let black = recorder_core::black_frames_force_refresh(self.black_streak);
        if !refresh_needed(&current, &observed, self.black_streak) && !black {
            return Ok(false);
        }
        if !topology && !handles && black && self.rebound_for_black {
            return Ok(false);
        }
        if !topology && !handles && black {
            self.rebound_for_black = true;
        }
        self.last_list = observed;
        let mut desktop = match Desktop::open() {
            Ok(desktop) => desktop,
            Err(err) => {
                log(&format!("display refresh: {err}"));
                return Ok(false);
            }
        };
        if desktop.descriptions().is_empty() {
            self.capture_held = true;
            self.resume_not_before = Some(Instant::now() + Duration::from_secs(3));
            self.pause_same_session("no displays (same session)");
            return Ok(false);
        }
        desktop.exclude(&self.excluded);
        let changed = displays_changed(self.desktop.descriptions(), desktop.descriptions())
            || handles_changed(self.desktop.descriptions(), desktop.descriptions())
            || self.placeholder;
        let geometry = displays_changed(self.desktop.descriptions(), desktop.descriptions());
        if geometry {
            match self.pending_since {
                None => {
                    self.pending_since = Some(Instant::now());
                    return Ok(false);
                }
                Some(since) if !stable_long_enough(since.elapsed()) => return Ok(false),
                Some(_) => self.pending_since = None,
            }
        } else {
            self.pending_since = None;
        }
        if !changed && self.single_fail < 3 {
            self.desktop = desktop;
            self.black_streak = 0;
            return Ok(false);
        }
        self.single_fail = 0;
        self.rebound_for_black = false;
        self.retarget(ffmpeg, desktop)
    }

    fn take_power_change(&mut self) -> Option<PowerFlags> {
        let next = crate::displays::power_flags();
        if next == self.power {
            None
        } else {
            Some(next)
        }
    }

    fn apply_power_flags(&mut self, next: PowerFlags) -> bool {
        let previous = self.power;
        if previous == next {
            return false;
        }
        let was_held = previous.held();
        self.power = next;
        let held = next.held();
        self.system_held = held;
        if held && !was_held {
            self.resume_not_before = None;
            live::set_lock_hold(true);
            self.pause_same_session(&format!("{} (same session)", hold_reason(next)));
            return true;
        }
        if held && hold_reason(previous) != hold_reason(next) {
            log(&format!("still paused: {}", hold_reason(next)));
        }
        if !held && was_held && !self.user_paused && !self.disk_held && !self.perm_held {
            log("power clear; resuming the same session when displays are back");
            self.capture_held = true;
            self.resume_not_before = Some(Instant::now() + Duration::from_secs(3));
            return false;
        }
        if !held && was_held {
            log(&format!(
                "power clear; staying paused ({})",
                if self.perm_held {
                    "screen recording permission"
                } else if self.user_paused {
                    "user"
                } else {
                    "disk"
                }
            ));
        }
        false
    }

    /// Close the encoder and stay on this session. A second call while already
    /// paused does not add another log line.
    fn pause_same_session(&mut self, reason: &str) {
        let fresh = !self.paused || self.segment.is_some();
        let _ = self.close_segment();
        self.clock.pause(Instant::now());
        self.note_shown();
        self.paused = true;
        self.sync_live(Phase::Paused);
        if fresh {
            log(&format!("paused: {reason}"));
        }
    }

    fn permission_ready(&mut self) -> bool {
        if !crate::permission::screen_recording_allowed() {
            return false;
        }
        test_capture_ok()
    }

    /// Returns true when this check newly paused the session for permission.
    fn note_permission(&mut self) -> bool {
        let preflight = crate::permission::screen_recording_allowed();
        if self.perm_held {
            if preflight && test_capture_ok() {
                log("screen recording permission is back");
                self.perm_held = false;
                self.perm_dialog_shown = false;
                self.perm_fail_streak = 0;
                if !self.user_paused && !self.disk_held && !self.power.held() {
                    self.capture_held = true;
                    self.resume_not_before = Some(Instant::now());
                }
            }
            return false;
        }
        if preflight {
            self.perm_fail_streak = 0;
            return false;
        }
        self.perm_fail_streak = self.perm_fail_streak.saturating_add(1);
        let capture_bad = !test_capture_ok();
        if self.perm_fail_streak < 2 && !capture_bad {
            log("screen recording preflight failed once; waiting for a second check");
            return false;
        }
        self.perm_held = true;
        self.capture_held = false;
        self.resume_not_before = None;
        self.pause_same_session("screen recording permission");
        true
    }

    /// Open the next segment after a pause that was not requested by the user.
    fn try_resume(&mut self, ffmpeg: &Path) -> bool {
        if self.user_paused || self.disk_held || self.perm_held || self.power.held() || !self.paused {
            return false;
        }
        if !self.capture_held && self.resume_not_before.is_none() {
            return false;
        }
        if self.resume_not_before.is_some_and(|when| Instant::now() < when) {
            return false;
        }
        match self.reopen_capture(ffmpeg) {
            Ok(()) => {
                self.capture_held = false;
                self.resume_not_before = None;
                self.reopen_failures = 0;
                self.empty_grabs = 0;
                self.black_streak = 0;
                self.rebound_for_black = false;
                self.paused = false;
                self.system_held = false;
                self.clock.resume(Instant::now());
                self.note_shown();
                self.next_frame = Instant::now() + self.frame_interval;
                self.last_frame_at = Instant::now();
                self.sync_live(Phase::Recording);
                live::set_lock_hold(false);
                log("resumed: same session");
                true
            }
            Err(message) => {
                self.reopen_failures = self.reopen_failures.saturating_add(1);
                self.capture_held = true;
                self.paused = true;
                let wait = if self.reopen_failures > 6 { 15 } else { 3 };
                self.resume_not_before = Some(Instant::now() + Duration::from_secs(wait));
                if self.reopen_failures == 1 || self.reopen_failures % 10 == 0 {
                    log(&format!(
                        "resume waiting ({message}); attempt {}",
                        self.reopen_failures
                    ));
                }
                false
            }
        }
    }

    fn reopen_capture(&mut self, ffmpeg: &Path) -> Result<(), String> {
        if self.segment.is_some() {
            let _ = self.close_segment();
        }
        let desktop = Desktop::open().map_err(|_| "displays are not ready".to_string())?;
        if desktop.descriptions().is_empty() {
            return Err("no displays".into());
        }
        self.install_desktop(desktop)?;
        let grabbed = self.desktop.grab();
        let expected = self.desktop.inputs().len();
        if expected > 0 && grabbed.is_empty() {
            return Err("capture handles are not ready".into());
        }
        self.open_and_write(ffmpeg)?;
        Ok(())
    }

    fn retarget(&mut self, ffmpeg: &Path, desktop: Desktop) -> Result<bool, String> {
        let recording = self.segment.is_some();
        if recording {
            let _ = self.close_segment();
        }
        self.install_desktop(desktop)?;
        log(&format!(
            "displays changed; canvas {}x{}",
            self.layout.canvas_width, self.layout.canvas_height
        ));
        if recording {
            self.open_and_write(ffmpeg)?;
            self.next_frame = Instant::now() + self.frame_interval;
        }
        self.sync_live(self.current_phase());
        Ok(true)
    }

    fn install_desktop(&mut self, mut desktop: Desktop) -> Result<(), String> {
        live::set_monitors(included_inputs(desktop.descriptions(), &[]));
        desktop.exclude(&self.excluded);
        if desktop.inputs().is_empty() {
            self.placeholder = true;
            self.desktop = desktop;
            self.layout = Layout {
                canvas_width: PLACEHOLDER_EDGE,
                canvas_height: PLACEHOLDER_EDGE,
                output_width: PLACEHOLDER_EDGE,
                output_height: PLACEHOLDER_EDGE,
                monitors: Vec::new(),
            };
            self.border_rects.clear();
            self.black_streak = 0;
            return Ok(());
        }
        let mut layout = layout_monitors(
            desktop.inputs(),
            OutputLimits {
                max_width: 16_384,
                max_height: 16_384,
            },
        )
        .map_err(|err| err.to_string())?;
        let (output_w, output_h) = if self.target_width >= 2 && self.target_height >= 2 {
            (self.target_width, self.target_height)
        } else {
            scaled_output(
                layout.canvas_width,
                layout.canvas_height,
                self.resolution,
            )
        };
        layout.output_width = output_w;
        layout.output_height = output_h;
        self.border_rects = border_rects_for(desktop.inputs());
        self.placeholder = false;
        self.black_streak = 0;
        self.desktop = desktop;
        self.layout = layout;
        Ok(())
    }

    fn current_phase(&self) -> Phase {
        if self.paused {
            Phase::Paused
        } else {
            Phase::Recording
        }
    }

    fn write_frame(&mut self) -> Result<(), String> {
        let bytes = if self.placeholder {
            render_frame(&native_layout(&self.layout), &[]).map_err(|err| err.to_string())?
        } else {
            let grabbed = self.desktop.grab();
            let expected = self.desktop.inputs().len();
            if expected > 0 && grabbed.is_empty() {
                self.empty_grabs = self.empty_grabs.saturating_add(1);
            } else {
                self.empty_grabs = 0;
            }
            if grabbed.len() < expected {
                self.single_fail = self.single_fail.saturating_add(1);
            } else {
                self.single_fail = 0;
            }
            if all_failed_or_black(&grabbed, expected) {
                self.black_streak = self.black_streak.saturating_add(1);
            } else {
                self.black_streak = 0;
                self.rebound_for_black = false;
            }
            self.frames_sent = self.frames_sent.saturating_add(1);
            let elapsed = self.clock.read(Instant::now()).as_secs_f64();
            let behind = elapsed >= 60.0
                && pace_is_behind(
                    self.frames_sent,
                    elapsed,
                    1.0 / self.frame_interval.as_secs_f64().max(0.05),
                );
            live::set_pace_warning(behind);
            let borrowed: Vec<FramePixels<'_>> = grabbed
                .iter()
                .map(|frame| FramePixels {
                    id: &frame.id,
                    width: frame.width,
                    height: frame.height,
                    rgba: &frame.rgba,
                })
                .collect();
            render_frame(&native_layout(&self.layout), &borrowed).map_err(|err| err.to_string())?
        };
        let segment = self
            .segment
            .as_mut()
            .ok_or_else(|| "encoder is not running".to_string())?;
        let stdin = segment
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| "encoder pipe is closed".to_string())?;
        stdin
            .write_all(&bytes)
            .map_err(|err| format!("encoder stopped: {err}"))?;
        stdin
            .flush()
            .map_err(|err| format!("encoder stopped: {err}"))?;
        self.last_frame_at = Instant::now();
        self.touch_open_note();
        Ok(())
    }

    fn upsert_note(&mut self, name: &str, open_ms: u64, opened_unix_ms: u64) {
        if let Some(note) = self.manifest.segments.iter_mut().find(|note| note.name == name) {
            if open_ms > 0 {
                note.open_ms = open_ms;
            }
            if note.opened_unix_ms == 0 && opened_unix_ms > 0 {
                note.opened_unix_ms = opened_unix_ms;
            }
        } else {
            self.manifest.segments.push(SegmentNote {
                name: name.to_string(),
                canvas_width: self.layout.canvas_width,
                canvas_height: self.layout.canvas_height,
                output_width: self.layout.output_width,
                output_height: self.layout.output_height,
                open_ms,
                opened_unix_ms,
            });
        }
        let _ = write_manifest(&self.dir.join("manifest.json"), &self.manifest);
    }

    fn touch_open_note(&mut self) {
        if self
            .last_note
            .is_some_and(|noted| noted.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        let Some(segment) = &self.segment else {
            return;
        };
        let open_ms = u64::try_from(segment.started.elapsed().as_millis()).unwrap_or(0);
        let name = segment.name.clone();
        self.last_note = Some(Instant::now());
        self.upsert_note(&name, open_ms, 0);
    }

    fn close_segment(&mut self) -> Result<(), String> {
        let Some(mut segment) = self.segment.take() else {
            return Ok(());
        };
        drop(segment.child.stdin.take());
        let open_ms = u64::try_from(segment.started.elapsed().as_millis()).unwrap_or(0);
        let encoder_pid = segment.child.id();
        let started = Instant::now();
        let mut quiet_since = Instant::now();
        let mut previous = fs::metadata(&segment.path).map(|meta| meta.len()).unwrap_or(0);
        let status = loop {
            match segment.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    let size = fs::metadata(&segment.path).map(|meta| meta.len()).unwrap_or(0);
                    if size > previous {
                        quiet_since = Instant::now();
                    }
                    if started.elapsed() >= Duration::from_secs(2)
                        && !keep_waiting_for_encoder(
                            previous,
                            size,
                            started.elapsed(),
                            quiet_since.elapsed(),
                        )
                    {
                        let _ = segment.child.kill();
                        let _ = segment.child.wait();
                        crate::instance::forget_child(encoder_pid);
                        return Err(crate::i18n::t("encoder.flush"));
                    }
                    previous = size;
                    self.clock.bank(Instant::now());
                    thread::sleep(Duration::from_millis(200));
                }
                Err(err) => {
                crate::instance::forget_child(encoder_pid);
                return Err(err.to_string());
            }
            }
        };
        crate::instance::forget_child(encoder_pid);
        if status.success() && mp4_looks_finalized(&segment.path) {
            let name = segment.name.clone();
            self.upsert_note(&name, open_ms, 0);
            if !self.manifest.completed_segments.iter().any(|item| item == &name) {
                self.manifest.completed_segments.push(name);
            }
            let _ = write_manifest(&self.dir.join("manifest.json"), &self.manifest);
            Ok(())
        } else {
            Err(format!(
                "segment {} did not finalize ({status})",
                segment.path.display()
            ))
        }
    }
}

enum Note {
    Live,
    Clock,
    Phase(Phase),
    Permission,
    Info {
        title: String,
        body: String,
    },
    Finished {
        path: Option<PathBuf>,
        title: String,
        body: String,
        can_retry: bool,
    },
    Exit,
}

fn border_rects_for(inputs: &[recorder_core::MonitorInput]) -> Vec<BorderRect> {
    let points = cfg!(target_os = "macos");
    inputs
        .iter()
        .map(|monitor| {
            let (x, y, w, h) = recorder_core::border_frame(
                points,
                monitor.origin_x,
                monitor.origin_y,
                monitor.origin_width,
                monitor.origin_height,
                monitor.pixel_width,
                monitor.pixel_height,
            );
            BorderRect { x, y, w, h }
        })
        .collect()
}

fn native_layout(layout: &Layout) -> Layout {
    let mut native = layout.clone();
    native.output_width = native.canvas_width.max(2);
    native.output_height = native.canvas_height.max(2);
    native
}

fn mac_fallback_videos() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let folder = paths::mac_movies_dir();
        let _ = fs::create_dir_all(&folder);
        return Some(folder);
    }
    #[cfg(not(target_os = "macos"))]
    paths::videos_dir()
}

fn disk_is_low(dir: &Path, bytes_per_frame: u64) -> bool {
    let needed = bytes_per_frame.saturating_mul(60).max(64 * 1024 * 1024);
    crate::disk::free_bytes(dir).is_some_and(|free| free < needed)
}

fn refuse_if_disk_low(dir: &Path, needed: u64) -> Option<String> {
    let free = crate::disk::free_bytes(dir)?;
    if free < needed {
        Some(crate::i18n::fill(
            "dialog.disk.body",
            &[
                ("folder", &dir.display().to_string()),
                ("gb", &format_gb(needed)),
            ],
        ))
    } else {
        None
    }
}

fn open_ms_by_name(dir: &Path) -> std::collections::HashMap<String, (u64, u64)> {
    read_manifest(&dir.join("manifest.json"))
        .map(|manifest| {
            manifest
                .segments
                .into_iter()
                .map(|note| (note.name, (note.open_ms, note.opened_unix_ms)))
                .collect()
        })
        .unwrap_or_default()
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(0))
        .unwrap_or(0)
}

fn file_mtime_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(0))
        .unwrap_or(0)
}

fn prune_old_scraps(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("kept-") {
            continue;
        }
        let old = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| recorder_core::scrap_is_old(age.as_secs()));
        if old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn reconcile_published(dir: &Path) {
    let listed = fs::read_to_string(dir.join("published-names.txt")).unwrap_or_default();
    let published: Vec<String> = listed
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    if !published.is_empty() {
        release_published_segments(dir, &published);
    }
    let leftovers = segment_names(dir);
    if leftovers.is_empty() {
        let _ = remove_session_dir(dir);
        return;
    }
    if let Some(parent) = dir.parent() {
        let kept = parent.join(format!(
            "kept-{}",
            dir.file_name().and_then(|name| name.to_str()).unwrap_or("session")
        ));
        let _ = fs::create_dir_all(&kept);
        for name in leftovers {
            let _ = fs::rename(dir.join(&name), kept.join(&name));
        }
    }
    if segment_names(dir).is_empty() {
        let _ = remove_session_dir(dir);
    }
}

fn release_published_segments(dir: &Path, included: &[String]) {
    let _ = fs::write(dir.join("published-names.txt"), included.join("\n"));
    for name in included {
        if parse_segment_index(name).is_none() {
            continue;
        }
        let _ = fs::remove_file(dir.join(name));
        let _ = fs::remove_file(dir.join(format!("{name}.log")));
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("same-")
                || name.starts_with("norm-")
                || name.starts_with("batch-")
                || name == "concat.txt"
                || name == "filter-graph.txt"
                || name == JOINED_FILE_NAME
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    if segment_names(dir).is_empty() {
        if let Err(err) = remove_session_dir(dir) {
            log(&format!("session cleanup: {err}"));
        }
    } else {
        log(&format!(
            "kept segments that were not in the published file at {}",
            dir.display()
        ));
    }
}

fn test_capture_ok() -> bool {
    #[cfg(target_os = "macos")]
    {
        let Ok(desktop) = crate::capture::Desktop::open() else {
            return false;
        };
        let expected = desktop.inputs().len();
        let frames = desktop.grab();
        return !crate::capture::all_failed_or_black(&frames, expected);
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

fn post(app: &AppHandle, note: Note) {
    let generation = live::generation();
    let handle = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        let stale = matches!(
            note,
            Note::Phase(_) | Note::Finished { .. }
        ) && live::generation() != generation;
        if stale {
            return;
        }
        match note {
        Note::Live => crate::border::sync(&handle),
        Note::Clock => ui::refresh_clock(&handle),
        Note::Phase(phase) => ui::apply_phase(&handle, phase),
        Note::Permission => ui::permission_dialog(false),
        Note::Info { title, body } => ui::dialog(&title, &body),
        Note::Finished {
            path,
            title,
            body,
            can_retry,
        } => {
            if let Some(path) = path.as_ref().filter(|path| path.is_file()) {
                crate::store::set_latest(path);
            }
            ui::apply_phase(&handle, Phase::Idle);
            crate::live::end_session();
            ui::refresh_clock(&handle);
            crate::live::set_notice(Some(crate::live::Notice {
                title,
                body,
                path,
                can_retry,
            }));
        }
        Note::Exit => {
            ui::allow_exit_and_quit(&handle);
            #[cfg(target_os = "macos")]
            crate::mac_capture::reply_terminate();
        }
        }
    });
}
