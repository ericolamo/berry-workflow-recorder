//! File names, session ids, and the planning numbers for a workday recording.

use chrono::NaiveDateTime;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One frame per second. Enough for an AI review of a work screen, and the
/// main reason a full day stays near 1–2 GB.
pub const CAPTURE_FPS: u32 = 1;

/// Temporary segments are about 12 minutes, inside the 10–15 minute window.
/// A crash loses at most the segment that was still open.
pub const SEGMENT_DURATION: Duration = Duration::from_secs(12 * 60);

/// Encoded frames are scaled down so the whole canvas fits in this box.
/// Smaller desktops are not scaled up. 8192 is within what x264 and common
/// H.264 decoders accept on both edges. The resolution preset can be tighter.
pub const MAX_OUTPUT_WIDTH: u32 = 8192;
pub const MAX_OUTPUT_HEIGHT: u32 = 8192;

/// Assumed average compressed size of one frame at the production settings.
/// This is a planning figure for mostly static office screens, not a measurement.
const PLANNING_BYTES_PER_FRAME: u64 = 40 * 1024;

pub fn new_session_id(when: NaiveDateTime) -> String {
    when.format("%Y%m%d-%H%M%S").to_string()
}

/// Session folders sort by UTC so a zone change does not reorder them.
pub fn utc_session_id(unix_ms: i64) -> String {
    let Some(stamp) = chrono::DateTime::from_timestamp_millis(unix_ms) else {
        return "19700101T000000Z".into();
    };
    stamp.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Wall-clock stamp in the offset that was stored at Start, not the zone now.
pub fn wall_from_offset(unix_ms: i64, offset_secs: i32) -> NaiveDateTime {
    let Some(stamp) = chrono::DateTime::from_timestamp_millis(unix_ms) else {
        return NaiveDateTime::default();
    };
    (stamp + chrono::Duration::seconds(i64::from(offset_secs))).naive_utc()
}

/// `id`, then `id-2`, `id-3`, … while that directory already exists.
pub fn unique_session_name(id: &str, mut exists: impl FnMut(&str) -> bool) -> String {
    if !exists(id) {
        return id.to_string();
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{id}-{n}");
        if !exists(&candidate) || n >= 10_000 {
            return candidate;
        }
        n += 1;
    }
}

/// `Desktop/WorkflowRecording-YYYY-MM-DD-HHMM.mp4`, with `-2`, `-3`, … if that
/// name is already there.
pub fn unique_recording_path(
    desktop: &Path,
    when: NaiveDateTime,
    exists: impl FnMut(&Path) -> bool,
) -> PathBuf {
    let stem = when.format("WorkflowRecording-%Y-%m-%d-%H%M").to_string();
    unique_stem_path(desktop, &stem, exists)
}

/// `folder/stem.mp4`, then `stem-2.mp4`, `stem-3.mp4`, … when that name is taken.
pub fn unique_stem_path(
    folder: &Path,
    stem: &str,
    mut exists: impl FnMut(&Path) -> bool,
) -> PathBuf {
    let mut candidate = folder.join(format!("{stem}.mp4"));
    let mut n = 2u32;
    while exists(&candidate) && n < 10_000 {
        candidate = folder.join(format!("{stem}-{n}.mp4"));
        n += 1;
    }
    candidate
}

/// Rough archive size for a session of `duration`. An 8–10 hour day lands
/// around 1.1–1.5 GB at the planning rate. Motion-heavy screens can be larger.
pub fn rough_archive_bytes(duration: Duration) -> u64 {
    duration
        .as_secs()
        .saturating_mul(u64::from(CAPTURE_FPS))
        .saturating_mul(PLANNING_BYTES_PER_FRAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn noon() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 3)
            .unwrap()
            .and_hms_opt(14, 30, 5)
            .unwrap()
    }

    #[test]
    fn segment_length_is_inside_the_spec_window() {
        let minutes = SEGMENT_DURATION.as_secs() / 60;
        assert!((10..=15).contains(&minutes));
    }

    #[test]
    fn recording_name_uses_local_clock_minute() {
        let path = unique_recording_path(Path::new("/home/ada/Desktop"), noon(), |_| false);
        assert_eq!(
            path,
            PathBuf::from("/home/ada/Desktop/WorkflowRecording-2026-12-03-1430.mp4")
        );
    }

    #[test]
    fn one_utc_instant_keeps_one_folder_and_two_wall_clocks() {
        let unix_ms = chrono::DateTime::parse_from_rfc3339("2026-12-10T01:00:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(utc_session_id(unix_ms), "20261210T010000Z");
        assert_eq!(utc_session_id(unix_ms), utc_session_id(unix_ms));
        let taiwan = wall_from_offset(unix_ms, 8 * 3600);
        let pacific = wall_from_offset(unix_ms, -8 * 3600);
        assert_eq!(taiwan.format("%Y-%m-%d-%H%M").to_string(), "2026-12-10-0900");
        assert_eq!(pacific.format("%Y-%m-%d-%H%M").to_string(), "2026-12-09-1700");
        let mut seen = vec!["20261210T010000Z".to_string(), "20261210T010000Z-2".into()];
        let third = unique_session_name("20261210T010000Z", |name| seen.iter().any(|item| item == name));
        assert_eq!(third, "20261210T010000Z-3");
        assert_eq!(segment_name_order(), vec!["seg-0001.mp4", "seg-0002.mp4"]);
    }

    fn segment_name_order() -> Vec<String> {
        use crate::{list_segment_names, segment_name};
        let _ = segment_name(1);
        list_segment_names(["seg-0002.mp4", "seg-0001.mp4"])
    }

    #[test]
    fn recording_name_avoids_collisions() {
        let taken = [
            PathBuf::from("/desk/WorkflowRecording-2026-12-03-1430.mp4"),
            PathBuf::from("/desk/WorkflowRecording-2026-12-03-1430-2.mp4"),
        ];
        let path =
            unique_recording_path(Path::new("/desk"), noon(), |p| taken.iter().any(|t| t == p));
        assert_eq!(
            path,
            PathBuf::from("/desk/WorkflowRecording-2026-12-03-1430-3.mp4")
        );
    }

    #[test]
    fn session_id_sorts_chronologically() {
        assert_eq!(new_session_id(noon()), "20261203-143005");
    }

    #[test]
    fn workday_estimate_is_in_the_one_to_two_gigabyte_band() {
        let eight = rough_archive_bytes(Duration::from_secs(8 * 3600));
        let ten = rough_archive_bytes(Duration::from_secs(10 * 3600));
        let gb = 1024u64 * 1024 * 1024;
        assert!(eight > gb && eight < 2 * gb, "{eight}");
        assert!(ten > gb && ten < 2 * gb, "{ten}");
    }
}
