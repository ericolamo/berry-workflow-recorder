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

/// Try every segment first. If that join fails, try again without the last
/// file, which is the one a crash is most likely to have left unfinished.
pub fn concat_attempts(names: &[String]) -> Vec<Vec<String>> {
    if names.is_empty() {
        return Vec::new();
    }
    let mut attempts = vec![names.to_vec()];
    if names.len() > 1 {
        attempts.push(names[..names.len() - 1].to_vec());
    }
    attempts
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
    /// The folder can be removed. Either nothing was recorded, or the Desktop
    /// file is already in place.
    DiscardSession,
    /// `joined.mp4` is playable. Copy it to the Desktop, then remove the folder.
    PublishJoined,
    /// Concatenate these segment names, in order, then publish.
    Concat(Vec<String>),
}

pub fn decide_recovery(input: &RecoveryInput) -> RecoveryAction {
    if input.published_dest_exists == Some(true) {
        return RecoveryAction::DiscardSession;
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
            return true;
        }
        pos += size;
    }
    false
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
    fn concat_retries_without_the_tail_segment() {
        let names = vec!["seg-0001.mp4".into(), "seg-0002.mp4".into()];
        let attempts = concat_attempts(&names);
        assert_eq!(attempts[0], names);
        assert_eq!(attempts[1], vec!["seg-0001.mp4".to_string()]);
        assert_eq!(concat_attempts(&["seg-0001.mp4".into()]).len(), 1);
        assert!(concat_attempts(&[]).is_empty());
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
        assert_eq!(decide_recovery(&already), RecoveryAction::DiscardSession);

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
        assert!(segment_fault(&cut).is_none());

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
}
