//! Pure recording logic for Berry Workflow Recorder.
//!
//! Nothing in this crate opens a socket. FFmpeg is invoked by the app as a
//! local process, using the argument lists built here.

mod composite;
mod ffmpeg;
mod ffmpeg_bin;
mod hotplug;
mod layout;
mod naming;
mod place;
mod extras;
mod session;
mod single;
mod settings;
mod spawn;

pub use composite::{render_frame, CompositeError, FramePixels};
pub use extras::{
    apply_power, automatic_resume, border_dip, border_frame, bytes_needed_to_finish,
    bytes_needed_to_reencode,
    cloud_sync_hint, counts_as_save_failure, encoder_fault_ends_session, explicit_resume,
    hold_reason, icloud_desktop_and_documents, is_app_translocated, mac_app_needs_applications,
    keep_waiting_for_encoder,
    manifest_body_ok, may_terminate_recorded, merge_notices, pace_is_behind, prefix_long_path,
    quit_should_join, recorded_slice, scrap_is_old, woke_from_long_gap, RecordedClock,
    RECORDED_GAP,
    should_quarantine,
    stable_long_enough, tray_icon, HoldState, OsPower, PowerEvent, PowerFlags, RecoveryReport,
    ResumeChoice, TrayIcon,
    BORDER_SLOT_COUNT,
};
pub use ffmpeg::{
    next_join_strategy, reencode_scale_args,
    concat_args, concat_pad_script_args, duration_is_acceptable, duration_probe_args,
    encode_segment_args, even_side, ffmpeg_error_summary, join_batches, normalize_segment_args,
    pad_filter_graph, parse_frame_count, parse_media_duration, probe_args, EncodeSettings,
    JOIN_BATCH,
};
pub use hotplug::{
    black_frames_force_refresh, dedupe_mirrors, displays_changed, handles_changed, included_inputs,
    is_excluded,
    join_plan, layout_for, refresh_needed, simulate_hotplug, stable_id, DisplayDesc, JoinPlan,
    SimSegment, SimStep, BLACK_FRAME_LIMIT, PLACEHOLDER_EDGE,
};
pub use ffmpeg_bin::{ffmpeg_file_name, resolve_ffmpeg};
pub use layout::{
    layout_monitors, Layout, LayoutError, MonitorInput, OutputLimits, PlacedMonitor,
    ADJACENCY_TOLERANCE_PX,
};
pub use naming::{
    new_session_id, rough_archive_bytes, unique_recording_path, unique_session_name, unique_stem_path,
    utc_session_id, wall_from_offset, CAPTURE_FPS, MAX_OUTPUT_HEIGHT, MAX_OUTPUT_WIDTH,
    SEGMENT_DURATION,
};
pub use place::{
    deliver_recording, delivery_notice, fallback_folders, is_refusal, place_into,
    probe_failure_message, probe_writable, same_volume, Delivery, FolderRole, PlacementIo,
    SaveFolder, StdPlacement,
};
pub use session::{
    concat_attempts, concat_script, copy_file_durable, decide_recovery, duration_matches_open,
    elapsed_open_ms, join_attempts, list_segment_names, mp4_duration_secs, mp4_looks_finalized,
    parse_segment_index, read_manifest, read_published_marker, remove_session_dir, segment_fault,
    segment_fault_for, segment_fault_timed, segment_name, segments_not_published, should_auto_join,
    drop_for_slow_capture,
    write_manifest, write_published_marker,
    JoinedFile, Manifest, MonitorRecord, RecoveryAction, RecoveryInput, SegmentFault, SegmentNote,
    SegmentReadability, SessionError, JOINED_FILE_NAME, PUBLISHED_MARKER,
};
pub use single::{launch_step, LaunchStep};
pub use spawn::{command, CREATE_NO_WINDOW};
pub use settings::{
    estimate_8h_bytes, estimate_bytes, parse_settings, recording_file, render_stem,
    sanitize_computer, scaled_output, settings_json, validate_pattern, validate_save_folder,
    apply_settings_patch, DeletePolicy, Fps, PatternError, Resolution, Settings, SettingsPatch,
    DEFAULT_PATTERN,
    REFERENCE_CANVAS_HEIGHT, REFERENCE_CANVAS_WIDTH,
};
