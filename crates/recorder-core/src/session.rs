//! Segment files, the concat list, and what to do with a session after a crash.
//!
//! A session folder holds `seg-0001.mp4`, `seg-0002.mp4`, … plus `joined.mp4`
//! once they have been concatenated and `published.txt` once that file has
//! been copied to the Desktop. Recovery never deletes a folder it could not
//! turn into a playable file.

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const JOINED_FILE_NAME: &str = "joined.mp4";
pub const PUBLISHED_MARKER: &str = "published.txt";

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("segment name is not a plain file name")]
    BadSegmentName,
    #[error("{0}")]
    Message(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not read the session notes: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorRecord {
    pub id: String,
    pub canvas_x: u32,
    pub canvas_y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentNote {
    pub name: String,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    /// Milliseconds the encoder was open. Older notes leave this at 0.
    #[serde(default)]
    pub open_ms: u64,
    /// Unix millis when this segment's encoder was started. Older notes leave 0.
    #[serde(default)]
    pub opened_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub id: String,
    pub started_local: String,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub monitors: Vec<MonitorRecord>,
    pub completed_segments: Vec<String>,
    /// Size of each finished segment. Older manifests omit this and are treated
    /// as one canvas for the whole session.
    #[serde(default)]
    pub segments: Vec<SegmentNote>,
    /// Unix millis when Start was pressed. Older manifests leave this at 0.
    #[serde(default)]
    pub started_unix_ms: u64,
    /// Local offset from UTC, in seconds, at Start. Older manifests leave 0.
    #[serde(default)]
    pub utc_offset_secs: i32,
}

pub fn segment_name(index: u32) -> String {
    format!("seg-{index:04}.mp4")
}

pub fn parse_segment_index(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("seg-")?.strip_suffix(".mp4")?;
    if rest.len() != 4 || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

pub fn list_segment_names(entries: impl IntoIterator<Item = impl AsRef<str>>) -> Vec<String> {
    let mut found: Vec<(u32, String)> = entries
        .into_iter()
        .filter_map(|entry| {
            let name = entry.as_ref().to_string();
            parse_segment_index(&name).map(|index| (index, name))
        })
        .collect();
    found.sort_by_key(|(index, _)| *index);
    found.into_iter().map(|(_, name)| name).collect()
}

/// ffconcat script. Names must be basenames; FFmpeg resolves them next to the script.
pub fn concat_script(names: &[impl AsRef<str>]) -> Result<String, SessionError> {
    let mut out = String::from("ffconcat version 1.0\n");
    if names.is_empty() {
        return Err(SessionError::BadSegmentName);
    }
    for name in names {
        let name = name.as_ref();
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\'')
            || name.contains('\n')
        {
            return Err(SessionError::BadSegmentName);
        }
        out.push_str("file '");
        out.push_str(name);
        out.push_str("'\n");
    }
    Ok(out)
}

/// Joins to try. A normal save uses only the full list. The shorter list is
/// crash recovery, and only when the caller has already shown that the tail
/// file itself is unreadable. A join error is not a reason to drop a good piece.
pub fn concat_attempts(names: &[String]) -> Vec<Vec<String>> {
    join_attempts(names, false)
}

pub fn join_attempts(names: &[String], drop_unreadable_tail: bool) -> Vec<Vec<String>> {
    if names.is_empty() {
        return Vec::new();
    }
    let mut attempts = vec![names.to_vec()];
    if drop_unreadable_tail && names.len() > 1 {
        attempts.push(names[..names.len() - 1].to_vec());
    }
    attempts
}

/// Segment files that were not in the concat that was just published.
/// Those files stay on disk.
pub fn segments_not_published<'a>(all: &'a [String], published: &[String]) -> Vec<&'a String> {
    all.iter()
        .filter(|name| !published.iter().any(|kept| kept == *name))
        .collect()
}

/// A container duration covers the time the segment was open, within slack
/// for the encoder flushing the last fragment. Unknown open time (`0`) passes.
pub fn duration_matches_open(open_secs: f64, container_secs: f64) -> bool {
    if open_secs <= 1.0 {
        return true;
    }
    if container_secs <= 0.0 {
        return false;
    }
    let slack = (open_secs * 0.15).max(2.0);
    container_secs + slack >= open_secs
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentReadability {
    pub name: String,
    pub readable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedFile {
    pub present: bool,
    pub readable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryInput {
    /// `Some(true)` when `published.txt` names a Desktop file that is still there.
    /// `Some(false)` when the marker exists but the file does not.
    /// `None` when there is no marker.
    pub published_dest_exists: Option<bool>,
    pub joined: JoinedFile,
    pub segments: Vec<SegmentReadability>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryAction {
    /// The folder can be removed. Nothing recordable is left in it.
    DiscardSession,
    /// `joined.mp4` is playable. Copy it to the Desktop, then remove the folder.
    PublishJoined,
    /// Concatenate these segment names, in order, then publish.
    Concat(Vec<String>),
    /// The desktop file is already saved. Drop segments that were in it and
    /// set leftover scraps aside without another failure dialog.
    ReconcilePublished,
}

pub fn decide_recovery(input: &RecoveryInput) -> RecoveryAction {
    if input.published_dest_exists == Some(true) {
        if input.segments.is_empty() {
            return RecoveryAction::DiscardSession;
        }
        return RecoveryAction::ReconcilePublished;
    }
    if input.joined.present && input.joined.readable {
        return RecoveryAction::PublishJoined;
    }
    let readable: Vec<String> = input
        .segments
        .iter()
        .filter(|segment| segment.readable)
        .map(|segment| segment.name.clone())
        .collect();
    if readable.is_empty() {
        // A file with no moov atom will not become playable on a later launch.
        RecoveryAction::DiscardSession
    } else {
        RecoveryAction::Concat(readable)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentFault {
    Missing,
    Empty,
    Unfinished,
    NoVideo,
}

/// A piece can be joined when it is a finished MP4 with a video sample entry.
/// Empty files, a crash segment with no `moov`, and audio-only files are not.
pub fn segment_fault(path: &Path) -> Option<SegmentFault> {
    let Ok(meta) = fs::metadata(path) else {
        return Some(SegmentFault::Missing);
    };
    if meta.len() == 0 {
        return Some(SegmentFault::Empty);
    }
    if !mp4_looks_finalized(path) {
        return Some(SegmentFault::Unfinished);
    }
    if !mp4_has_video(path) {
        return Some(SegmentFault::NoVideo);
    }
    None
}

/// `open_ms` is how long the encoder was running. A structurally valid file
/// whose container is much shorter than that was cut off and is not usable.
pub fn segment_fault_for(path: &Path, open_ms: u64) -> Option<SegmentFault> {
    segment_fault_timed(path, open_ms, 0, 0)
}

/// How long the segment was open. A hard kill leaves `open_ms` at 0; the
/// file's modification time minus `opened_unix_ms` is the fallback.
pub fn elapsed_open_ms(open_ms: u64, opened_unix_ms: u64, file_mtime_unix_ms: u64) -> u64 {
    if open_ms > 0 {
        return open_ms;
    }
    if opened_unix_ms > 0 && file_mtime_unix_ms > opened_unix_ms {
        return file_mtime_unix_ms - opened_unix_ms;
    }
    0
}

pub fn segment_fault_timed(
    path: &Path,
    open_ms: u64,
    opened_unix_ms: u64,
    file_mtime_unix_ms: u64,
) -> Option<SegmentFault> {
    match segment_fault(path) {
        None => None,
        Some(SegmentFault::Unfinished) => {
            let open_secs =
                elapsed_open_ms(open_ms, opened_unix_ms, file_mtime_unix_ms) as f64 / 1000.0;
            if open_secs > 1.0 {
                let container = mp4_duration_secs(path).unwrap_or(0.0);
                if container > 0.0 && !duration_matches_open(open_secs, container) {
                    return Some(SegmentFault::Unfinished);
                }
            }
            Some(SegmentFault::Unfinished)
        }
        other => other,
    }
}

/// A finalized segment is never dropped for being slower than wall clock.
/// That comparison is only a hint for a file that did not finish.
pub fn drop_for_slow_capture(finalized: bool, open_secs: f64, container_secs: f64) -> bool {
    if finalized {
        return false;
    }
    open_secs > 1.0 && !duration_matches_open(open_secs, container_secs)
}

/// Startup should not repeat a join that already failed. A manual retry may.
pub fn should_auto_join(already_attempted: bool, manual: bool) -> bool {
    manual || !already_attempted
}

/// A playable MP4 has an `ftyp` header and a `moov` or `moof` box.
/// Bytes inside `mdat` are not searched, so a compressed `moov` string does
/// not count. A fragmented segment from a hard power-off still counts when
/// its header has `moof`.
pub fn mp4_looks_finalized(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return false;
    };
    if len < 16 {
        return false;
    }
    let mut header = [0u8; 8];
    if file.read(&mut header).ok() != Some(8) || &header[4..8] != b"ftyp" {
        return false;
    }
    let mut saw_movie = false;
    let mut pos = 0u64;
    while pos + 8 <= len {
        if file.seek(SeekFrom::Start(pos)).is_err() {
            return false;
        }
        let mut hdr = [0u8; 16];
        let Ok(n) = file.read(&mut hdr) else {
            return false;
        };
        if n < 8 {
            return false;
        }
        let mut size = u64::from(u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]));
        let kind = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let mut header_len = 8u64;
        if size == 1 {
            if n < 16 {
                return false;
            }
            size = u64::from_be_bytes(hdr[8..16].try_into().unwrap_or([0; 8]));
            header_len = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < header_len || pos.saturating_add(size) > len {
            return false;
        }
        if kind == *b"moov" || kind == *b"moof" {
            saw_movie = true;
        }
        pos += size;
    }
    // A torn write leaves a header whose size runs past EOF, which already
    // returned false, or a few leftover bytes that are not a whole box.
    if pos < len && len - pos >= 8 {
        return false;
    }
    saw_movie
}

#[cfg(test)]
pub fn iso_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()) as u32;
    let mut out = size.to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn mp4_has_video(path: &Path) -> bool {
    const TAGS: [&[u8]; 5] = [b"avc1", b"avc3", b"hvc1", b"hev1", b"mp4v"];
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return false;
    };
    if len < 12 {
        return false;
    }
    let head_len = (1024 * 1024).min(len as usize);
    let mut head = vec![0u8; head_len];
    if file.read(&mut head).ok().filter(|n| *n > 0).is_none() {
        return false;
    }
    if contains_tag(&head, &TAGS) {
        return true;
    }
    let tail_len = (4 * 1024 * 1024).min(len as usize);
    if len > head_len as u64 {
        if file
            .seek(SeekFrom::End(-(tail_len as i64)))
            .is_err()
        {
            return false;
        }
        let mut tail = vec![0u8; tail_len];
        if let Ok(n) = file.read(&mut tail) {
            return contains_tag(&tail[..n], &TAGS);
        }
    }
    false
}

fn contains_tag(bytes: &[u8], tags: &[&[u8]]) -> bool {
    tags.iter().any(|tag| bytes.windows(tag.len()).any(|window| window == *tag))
}

/// Duration in seconds from the MP4 boxes, without starting FFmpeg.
///
/// A faststart file uses `mvhd`. A fragmented segment (`empty_moov`) leaves
/// that duration at 0, so the sample durations in each `trun` are summed
/// with the `mdhd` timescale. `None` means the container did not say.
pub fn mp4_duration_secs(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < 16 {
        return None;
    }
    let mut state = DurationState::default();
    scan_boxes(&mut file, 0, len, &mut state, 0);
    state.seconds()
}

#[derive(Default)]
struct DurationState {
    movie_timescale: u32,
    movie_duration: u64,
    media_timescale: u32,
    fragment_duration: u64,
    trex: Vec<(u32, u32)>,
    sample_ticks: u64,
}

impl DurationState {
    fn seconds(&self) -> Option<f64> {
        if self.movie_timescale > 0 && self.movie_duration > 0 {
            return Some(self.movie_duration as f64 / f64::from(self.movie_timescale));
        }
        if self.media_timescale > 0 && self.sample_ticks > 0 {
            return Some(self.sample_ticks as f64 / f64::from(self.media_timescale));
        }
        if self.movie_timescale > 0 && self.fragment_duration > 0 {
            return Some(self.fragment_duration as f64 / f64::from(self.movie_timescale));
        }
        None
    }

    fn trex_duration(&self, track: u32) -> u32 {
        self.trex
            .iter()
            .find(|(id, _)| *id == track)
            .map(|(_, duration)| *duration)
            .unwrap_or(0)
    }
}

const MP4_CONTAINERS: [[u8; 4]; 9] = [
    *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"mvex", *b"edts", *b"dinf", *b"udta",
];

fn scan_boxes(file: &mut File, start: u64, end: u64, state: &mut DurationState, depth: u32) {
    if depth > 16 {
        return;
    }
    let mut pos = start;
    while pos + 8 <= end {
        let Some((header, size, kind)) = read_box_header(file, pos, end) else {
            return;
        };
        let body = pos + header;
        let next = pos + size;
        if &kind == b"moof" {
            scan_moof(file, body, next, state, depth + 1);
        } else if MP4_CONTAINERS.iter().any(|name| name == &kind) {
            scan_boxes(file, body, next, state, depth + 1);
        } else if &kind == b"mvhd" {
            if let Some((timescale, duration)) = read_media_time(file, body, next) {
                state.movie_timescale = timescale;
                state.movie_duration = duration;
            }
        } else if &kind == b"mdhd" && state.media_timescale == 0 {
            if let Some((timescale, _)) = read_media_time(file, body, next) {
                if timescale > 0 {
                    state.media_timescale = timescale;
                }
            }
        } else if &kind == b"mehd" {
            if let Some(duration) = read_mehd(file, body, next) {
                state.fragment_duration = duration;
            }
        } else if &kind == b"trex" {
            if let Some(entry) = read_trex(file, body, next) {
                state.trex.push(entry);
            }
        }
        pos = next;
    }
}

fn scan_moof(file: &mut File, start: u64, end: u64, state: &mut DurationState, depth: u32) {
    if depth > 16 {
        return;
    }
    let mut pos = start;
    while pos + 8 <= end {
        let Some((header, size, kind)) = read_box_header(file, pos, end) else {
            return;
        };
        let body = pos + header;
        let next = pos + size;
        if &kind == b"traf" {
            scan_traf(file, body, next, state, depth + 1);
        }
        pos = next;
    }
}

fn scan_traf(file: &mut File, start: u64, end: u64, state: &mut DurationState, depth: u32) {
    if depth > 16 {
        return;
    }
    let mut pos = start;
    let mut track = 0u32;
    let mut default_duration = 0u32;
    while pos + 8 <= end {
        let Some((header, size, kind)) = read_box_header(file, pos, end) else {
            return;
        };
        let body = pos + header;
        let next = pos + size;
        if &kind == b"tfhd" {
            if let Some((id, duration)) = read_tfhd(file, body, next) {
                track = id;
                default_duration = duration;
            }
            if default_duration == 0 {
                default_duration = state.trex_duration(track);
            }
        } else if &kind == b"trun" {
            let fallback = if default_duration > 0 {
                default_duration
            } else {
                state.trex_duration(track)
            };
            if let Some(ticks) = read_trun_ticks(file, body, next, fallback) {
                state.sample_ticks = state.sample_ticks.saturating_add(ticks);
            }
        }
        pos = next;
    }
}

fn read_box_header(file: &mut File, pos: u64, end: u64) -> Option<(u64, u64, [u8; 4])> {
    let mut hdr = [0u8; 16];
    if !read_at(file, pos, &mut hdr[..8]) {
        return None;
    }
    let mut size = u64::from(u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]));
    let kind = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let mut header = 8u64;
    if size == 1 {
        if !read_at(file, pos + 8, &mut hdr[..8]) {
            return None;
        }
        size = u64::from_be_bytes(hdr[..8].try_into().ok()?);
        header = 16;
    } else if size == 0 {
        size = end - pos;
    }
    if size < header || pos.saturating_add(size) > end {
        return None;
    }
    Some((header, size, kind))
}

fn read_at(file: &mut File, pos: u64, buf: &mut [u8]) -> bool {
    file.seek(SeekFrom::Start(pos)).is_ok() && file.read_exact(buf).is_ok()
}

fn read_media_time(file: &mut File, start: u64, end: u64) -> Option<(u32, u64)> {
    let available = end.saturating_sub(start).min(32) as usize;
    if available < 20 {
        return None;
    }
    let mut buf = [0u8; 32];
    if !read_at(file, start, &mut buf[..available]) {
        return None;
    }
    let version = buf[0];
    if version == 0 {
        let timescale = u32::from_be_bytes(buf[12..16].try_into().ok()?);
        let duration = u64::from(u32::from_be_bytes(buf[16..20].try_into().ok()?));
        Some((timescale, duration))
    } else if version == 1 && available >= 32 {
        let timescale = u32::from_be_bytes(buf[20..24].try_into().ok()?);
        let duration = u64::from_be_bytes(buf[24..32].try_into().ok()?);
        Some((timescale, duration))
    } else {
        None
    }
}

fn read_mehd(file: &mut File, start: u64, end: u64) -> Option<u64> {
    let available = end.saturating_sub(start).min(16) as usize;
    if available < 8 {
        return None;
    }
    let mut buf = [0u8; 16];
    if !read_at(file, start, &mut buf[..available]) {
        return None;
    }
    if buf[0] == 1 {
        if available < 12 {
            return None;
        }
        Some(u64::from_be_bytes(buf[4..12].try_into().ok()?))
    } else {
        Some(u64::from(u32::from_be_bytes(buf[4..8].try_into().ok()?)))
    }
}

fn read_trex(file: &mut File, start: u64, end: u64) -> Option<(u32, u32)> {
    if end.saturating_sub(start) < 20 {
        return None;
    }
    let mut buf = [0u8; 20];
    if !read_at(file, start, &mut buf) {
        return None;
    }
    // version/flags, track_ID, default_sample_description_index, default_sample_duration
    let track = u32::from_be_bytes(buf[4..8].try_into().ok()?);
    let duration = u32::from_be_bytes(buf[12..16].try_into().ok()?);
    Some((track, duration))
}

fn read_tfhd(file: &mut File, start: u64, end: u64) -> Option<(u32, u32)> {
    let available = end.saturating_sub(start).min(32) as usize;
    if available < 8 {
        return None;
    }
    let mut buf = [0u8; 32];
    if !read_at(file, start, &mut buf[..available]) {
        return None;
    }
    let flags = u32::from_be_bytes([0, buf[1], buf[2], buf[3]]);
    let track = u32::from_be_bytes(buf[4..8].try_into().ok()?);
    let mut offset = 8usize;
    if flags & 0x0000_0001 != 0 {
        offset += 8;
    }
    if flags & 0x0000_0002 != 0 {
        offset += 4;
    }
    let duration = if flags & 0x0000_0008 != 0 && offset + 4 <= available {
        u32::from_be_bytes(buf[offset..offset + 4].try_into().ok()?)
    } else {
        0
    };
    Some((track, duration))
}

fn read_trun_ticks(file: &mut File, start: u64, end: u64, default_duration: u32) -> Option<u64> {
    let len = end.saturating_sub(start);
    if len < 8 || len > 8 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    if !read_at(file, start, &mut buf) {
        return None;
    }
    let flags = u32::from_be_bytes([0, buf[1], buf[2], buf[3]]);
    let count = u32::from_be_bytes(buf[4..8].try_into().ok()?);
    if count > 1_000_000 {
        return None;
    }
    if flags & 0x0000_0100 == 0 {
        return Some(u64::from(default_duration).saturating_mul(u64::from(count)));
    }
    let mut offset = 8usize;
    if flags & 0x0000_0001 != 0 {
        offset += 4;
    }
    if flags & 0x0000_0004 != 0 {
        offset += 4;
    }
    let stride = 4
        + if flags & 0x0000_0200 != 0 { 4 } else { 0 }
        + if flags & 0x0000_0400 != 0 { 4 } else { 0 }
        + if flags & 0x0000_0800 != 0 { 4 } else { 0 };
    let mut ticks = 0u64;
    for index in 0..count as usize {
        let at = offset + index * stride;
        if at + 4 > buf.len() {
            break;
        }
        let duration = u32::from_be_bytes(buf[at..at + 4].try_into().ok()?);
        ticks = ticks.saturating_add(u64::from(duration));
    }
    Some(ticks)
}

pub fn read_manifest(path: &Path) -> Result<Manifest, SessionError> {
    let text = fs::read(path)?;
    Ok(serde_json::from_slice(&text)?)
}

pub fn write_manifest(path: &Path, manifest: &Manifest) -> Result<(), SessionError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_vec_pretty(manifest)?;
    atomic_write(path, &body)
}

pub fn write_published_marker(session_dir: &Path, dest: &Path) -> Result<(), SessionError> {
    let path = session_dir.join(PUBLISHED_MARKER);
    atomic_write(&path, dest.display().to_string().as_bytes())
}

pub fn read_published_marker(session_dir: &Path) -> Result<Option<PathBuf>, SessionError> {
    let path = session_dir.join(PUBLISHED_MARKER);
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(path)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(trimmed)))
    }
}

pub fn copy_file_durable(src: &Path, dest: &Path) -> Result<(), SessionError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let copied = fs::copy(src, dest)?;
    let on_disk = fs::metadata(dest)?.len();
    if copied != on_disk {
        return Err(SessionError::Message(
            "the Desktop copy is a different size than the recording".into(),
        ));
    }
    let file = File::open(dest)?;
    file.sync_all()?;
    Ok(())
}

pub fn remove_session_dir(dir: &Path) -> Result<(), SessionError> {
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), SessionError> {
    let tmp = path.with_extension("tmp");
    {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("awr-session-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seg(name: &str, readable: bool) -> SegmentReadability {
        SegmentReadability {
            name: name.into(),
            readable,
        }
    }

    #[test]
    fn segment_names_sort_by_index_not_dictionary_order_traps() {
        assert_eq!(segment_name(1), "seg-0001.mp4");
        assert_eq!(segment_name(10), "seg-0010.mp4");
        let names = list_segment_names([
            "notes.txt",
            "seg-0010.mp4",
            "joined.mp4",
            "seg-0002.mp4",
            "seg-2.mp4",
            "seg-0001.mp4",
        ]);
        assert_eq!(names, vec!["seg-0001.mp4", "seg-0002.mp4", "seg-0010.mp4"]);
    }

    #[test]
    fn concat_script_rejects_paths() {
        let script = concat_script(&["seg-0001.mp4", "seg-0002.mp4"]).unwrap();
        assert!(script.starts_with("ffconcat version 1.0\n"));
        assert!(script.contains("file 'seg-0001.mp4'\n"));
        assert!(concat_script(&["../seg-0001.mp4"]).is_err());
        assert!(concat_script(&["seg-0001.mp4'"]).is_err());
        let empty: [&str; 0] = [];
        assert!(concat_script(&empty).is_err());
    }

    #[test]
    fn concat_keeps_every_readable_piece() {
        let names = vec!["seg-0001.mp4".into(), "seg-0002.mp4".into()];
        let attempts = concat_attempts(&names);
        assert_eq!(attempts, vec![names.clone()]);
        assert_eq!(concat_attempts(&["seg-0001.mp4".into()]).len(), 1);
        assert!(concat_attempts(&[]).is_empty());
        let crash = join_attempts(&names, true);
        assert_eq!(crash[0], names);
        assert_eq!(crash[1], vec!["seg-0001.mp4".to_string()]);
        let left = segments_not_published(&names, &["seg-0001.mp4".into()]);
        assert_eq!(left, vec![&"seg-0002.mp4".to_string()]);
        assert!(segments_not_published(&names, &names).is_empty());
        assert!(duration_matches_open(0.0, 0.0));
        assert!(duration_matches_open(20.0, 19.0));
        assert!(!duration_matches_open(20.0, 10.0));
        assert!(!duration_matches_open(20.0, 0.0));
        assert_eq!(elapsed_open_ms(5_000, 1_000, 9_000), 5_000);
        assert_eq!(elapsed_open_ms(0, 1_000, 21_000), 20_000);
        assert!(!duration_matches_open(
            elapsed_open_ms(0, 1_000, 21_000) as f64 / 1000.0,
            5.0
        ));
        assert!(should_auto_join(false, false));
        assert!(!should_auto_join(true, false));
        assert!(should_auto_join(true, true));
        assert!(!drop_for_slow_capture(true, 12.0 * 60.0, 8.0 * 60.0));
        assert!(drop_for_slow_capture(false, 12.0 * 60.0, 5.0));
    }

    #[test]
    fn a_slow_finalized_segment_is_kept() {
        let dir = scratch();
        let path = dir.join("slow.mp4");
        let mut bytes = iso_box(b"ftyp", b"isom");
        bytes.extend(iso_box(b"moov", b"avc1"));
        fs::write(&path, bytes).unwrap();
        assert!(segment_fault(&path).is_none());
        assert!(segment_fault_timed(&path, 12 * 60 * 1000, 1_000, 13 * 60 * 1000).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn recovery_decisions() {
        let readable = RecoveryInput {
            published_dest_exists: None,
            joined: JoinedFile {
                present: false,
                readable: false,
            },
            segments: vec![seg("seg-0001.mp4", true), seg("seg-0002.mp4", false)],
        };
        assert_eq!(
            decide_recovery(&readable),
            RecoveryAction::Concat(vec!["seg-0001.mp4".into()])
        );

        let already = RecoveryInput {
            published_dest_exists: Some(true),
            joined: JoinedFile {
                present: true,
                readable: true,
            },
            segments: vec![seg("seg-0001.mp4", true)],
        };
        assert_eq!(
            decide_recovery(&already),
            RecoveryAction::ReconcilePublished
        );
        let already_clean = RecoveryInput {
            published_dest_exists: Some(true),
            joined: JoinedFile {
                present: false,
                readable: false,
            },
            segments: vec![],
        };
        assert_eq!(decide_recovery(&already_clean), RecoveryAction::DiscardSession);

        let joined = RecoveryInput {
            published_dest_exists: None,
            joined: JoinedFile {
                present: true,
                readable: true,
            },
            segments: vec![seg("seg-0001.mp4", true)],
        };
        assert_eq!(decide_recovery(&joined), RecoveryAction::PublishJoined);

        let corrupt = RecoveryInput {
            published_dest_exists: None,
            joined: JoinedFile {
                present: false,
                readable: false,
            },
            segments: vec![seg("seg-0001.mp4", false)],
        };
        assert_eq!(decide_recovery(&corrupt), RecoveryAction::DiscardSession);

        let empty = RecoveryInput {
            published_dest_exists: None,
            joined: JoinedFile {
                present: false,
                readable: false,
            },
            segments: vec![],
        };
        assert_eq!(decide_recovery(&empty), RecoveryAction::DiscardSession);

        let deleted_desktop = RecoveryInput {
            published_dest_exists: Some(false),
            joined: JoinedFile {
                present: true,
                readable: true,
            },
            segments: vec![],
        };
        assert_eq!(
            decide_recovery(&deleted_desktop),
            RecoveryAction::PublishJoined
        );
    }

    #[test]
    fn moov_check_and_durable_copy() {
        let dir = scratch();
        let bad = dir.join("partial.mp4");
        fs::write(&bad, b"\x00\x00\x00\x18ftypisom").unwrap();
        assert!(!mp4_looks_finalized(&bad));
        assert_eq!(segment_fault(&bad), Some(SegmentFault::Unfinished));
        let empty = dir.join("empty.mp4");
        fs::write(&empty, b"").unwrap();
        assert_eq!(segment_fault(&empty), Some(SegmentFault::Empty));
        let audio = dir.join("audio.mp4");
        let mut audio_bytes = iso_box(b"ftyp", b"isom");
        audio_bytes.extend(iso_box(b"moov", b"mp4a"));
        fs::write(&audio, audio_bytes).unwrap();
        assert_eq!(segment_fault(&audio), Some(SegmentFault::NoVideo));
        let buried = dir.join("buried.mp4");
        let mut buried_bytes = iso_box(b"ftyp", b"isom");
        buried_bytes.extend(iso_box(b"mdat", b"moov"));
        fs::write(&buried, buried_bytes).unwrap();
        assert_eq!(segment_fault(&buried), Some(SegmentFault::Unfinished));
        let frag = dir.join("frag.mp4");
        let mut frag_bytes = iso_box(b"ftyp", b"isom");
        frag_bytes.extend(iso_box(b"moov", b"avc1"));
        frag_bytes.extend(iso_box(b"moof", b"traf"));
        fs::write(&frag, &frag_bytes).unwrap();
        assert!(segment_fault(&frag).is_none());
        let cut = dir.join("cut.mp4");
        let mut cut_bytes = frag_bytes.clone();
        cut_bytes.extend_from_slice(&0x0000_1000u32.to_be_bytes());
        cut_bytes.extend_from_slice(b"mdat");
        fs::write(&cut, &cut_bytes).unwrap();
        assert_eq!(segment_fault(&cut), Some(SegmentFault::Unfinished));

        let good = dir.join("done.mp4");
        let mut bytes = iso_box(b"ftyp", b"isom");
        bytes.extend(iso_box(b"moov", b"mvhd"));
        fs::write(&good, &bytes).unwrap();
        assert!(mp4_looks_finalized(&good));

        let dest = dir.join("nested").join("WorkflowRecording.mp4");
        copy_file_durable(&good, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), bytes);

        let manifest = Manifest {
            version: 1,
            id: "20261203-143005".into(),
            started_local: "2026-12-03 14:30".into(),
            canvas_width: 100,
            canvas_height: 80,
            output_width: 100,
            output_height: 80,
            monitors: vec![],
            completed_segments: vec!["seg-0001.mp4".into()],
            segments: vec![],
            started_unix_ms: 0,
            utc_offset_secs: 0,
        };
        let manifest_path = dir.join("manifest.json");
        write_manifest(&manifest_path, &manifest).unwrap();
        let loaded: Manifest = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        assert_eq!(loaded, manifest);

        write_published_marker(&dir, &dest).unwrap();
        assert_eq!(read_published_marker(&dir).unwrap().unwrap(), dest);

        remove_session_dir(&dir).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn duration_comes_from_mvhd_or_from_fragment_samples() {
        let dir = scratch();
        let fast = dir.join("fast.mp4");
        let mut bytes = iso_box(b"ftyp", b"isom");
        bytes.extend(iso_box(b"moov", &iso_box(b"mvhd", &time_v0(1000, 4000))));
        fs::write(&fast, &bytes).unwrap();
        assert!((mp4_duration_secs(&fast).unwrap() - 4.0).abs() < 0.001);

        let frag = dir.join("frag.mp4");
        let mut moov = iso_box(b"mvhd", &time_v0(1000, 0));
        moov.extend(iso_box(
            b"trak",
            &iso_box(b"mdia", &iso_box(b"mdhd", &time_v0(16_384, 0))),
        ));
        let mut tfhd = vec![0, 0, 0, 0x08];
        tfhd.extend_from_slice(&1u32.to_be_bytes());
        tfhd.extend_from_slice(&16_384u32.to_be_bytes());
        let mut trun = vec![0, 0, 0, 0];
        trun.extend_from_slice(&4u32.to_be_bytes());
        let traf = {
            let mut body = iso_box(b"tfhd", &tfhd);
            body.extend(iso_box(b"trun", &trun));
            iso_box(b"traf", &body)
        };
        let mut file = iso_box(b"ftyp", b"isom");
        file.extend(iso_box(b"moov", &moov));
        file.extend(iso_box(b"moof", &traf));
        fs::write(&frag, &file).unwrap();
        assert!((mp4_duration_secs(&frag).unwrap() - 4.0).abs() < 0.001);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fragmented_ffmpeg_duration_is_read_from_the_file() {
        let dir = scratch();
        let path = dir.join("seg.mp4");
        let status = crate::command("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=16x16:r=1",
                "-frames:v",
                "4",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-an",
                "-movflags",
                "+frag_keyframe+empty_moov+default_base_moof",
            ])
            .arg(&path)
            .status();
        let Ok(status) = status else {
            let _ = fs::remove_dir_all(&dir);
            return;
        };
        if !status.success() {
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        let secs = mp4_duration_secs(&path).unwrap_or(0.0);
        assert!((secs - 4.0).abs() < 0.05, "parsed {secs}");
        let _ = fs::remove_dir_all(&dir);
    }

    fn time_v0(timescale: u32, duration: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 20];
        bytes[12..16].copy_from_slice(&timescale.to_be_bytes());
        bytes[16..20].copy_from_slice(&duration.to_be_bytes());
        bytes
    }
}
