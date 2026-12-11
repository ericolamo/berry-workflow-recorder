//! Move a finished recording into the folder the user chose.
//!
//! Same-volume saves are a rename. Other volumes are copied to a temporary
//! name in the destination folder and then renamed. A folder that refuses
//! the write is skipped so the caller can try Videos, then Documents.

use std::io;
use std::path::{Path, PathBuf};

pub const PLACE_ATTEMPTS: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderRole {
    Chosen,
    Videos,
    Documents,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFolder {
    pub path: PathBuf,
    pub role: FolderRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub path: PathBuf,
    /// None when the file stayed in the session folder.
    pub role: Option<FolderRole>,
    pub refused: Vec<PathBuf>,
    pub other_failures: Vec<PathBuf>,
}

impl Delivery {
    pub fn kept_in_session(&self) -> bool {
        self.role.is_none()
    }
}

pub fn fallback_folders(
    chosen: PathBuf,
    videos: Option<PathBuf>,
    documents: Option<PathBuf>,
) -> Vec<SaveFolder> {
    let mut folders = vec![SaveFolder {
        path: chosen.clone(),
        role: FolderRole::Chosen,
    }];
    if let Some(videos) = videos {
        if videos != chosen {
            folders.push(SaveFolder {
                path: videos,
                role: FolderRole::Videos,
            });
        }
    }
    if let Some(documents) = documents {
        if !folders.iter().any(|folder| folder.path == documents) {
            folders.push(SaveFolder {
                path: documents,
                role: FolderRole::Documents,
            });
        }
    }
    folders
}

pub trait PlacementIo {
    fn same_volume(&self, src: &Path, dest_dir: &Path) -> bool;
    fn create_dir_all(&mut self, dir: &Path) -> io::Result<()>;
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    fn copy(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_file(&mut self, path: &Path) -> io::Result<()>;
    fn exists(&self, path: &Path) -> bool;
    fn pause(&mut self);
}

pub struct StdPlacement;

impl PlacementIo for StdPlacement {
    fn same_volume(&self, src: &Path, dest_dir: &Path) -> bool {
        same_volume(src, dest_dir)
    }

    fn create_dir_all(&mut self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn copy(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let copied = std::fs::copy(from, to)?;
        let on_disk = std::fs::metadata(to)?.len();
        if copied != on_disk {
            let _ = std::fs::remove_file(to);
            return Err(io::Error::other(
                "the copy is a different size than the recording",
            ));
        }
        std::fs::File::open(to)?.sync_all()?;
        Ok(())
    }

    fn remove_file(&mut self, path: &Path) -> io::Result<()> {
        match std::fs::remove_file(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn pause(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

/// Access denied, and the sharing locks OneDrive uses while it touches a file.
pub fn is_refusal(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::PermissionDenied {
        return true;
    }
    // Windows: ERROR_ACCESS_DENIED 5, ERROR_SHARING_VIOLATION 32, ERROR_LOCK_VIOLATION 33.
    matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

pub fn same_volume(src: &Path, dest_dir: &Path) -> bool {
    match (volume_key(src), volume_key(dest_dir)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn volume_key(path: &Path) -> Option<String> {
    let absolute = std::path::absolute(path).ok()?;
    #[cfg(windows)]
    {
        for component in absolute.components() {
            if let std::path::Component::Prefix(prefix) = component {
                return Some(prefix.as_os_str().to_string_lossy().into_owned());
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        let mut cursor = absolute;
        loop {
            if let Ok(meta) = std::fs::metadata(&cursor) {
                return Some(format!("dev:{}", meta.dev()));
            }
            if !cursor.pop() {
                return None;
            }
        }
    }
}

pub fn partial_path(dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    dest.with_file_name(format!("{name}.partial"))
}

pub fn place_into(src: &Path, dest: &Path, io: &mut impl PlacementIo) -> io::Result<()> {
    let widened = crate::prefix_long_path(&dest.to_string_lossy());
    let dest = Path::new(&widened);
    let parent = dest
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(dest);
    io.create_dir_all(parent)?;
    if io.same_volume(src, parent) {
        match retry_rename(io, src, dest) {
            Ok(()) => return Ok(()),
            Err(err) if is_cross_device(&err) => {}
            Err(err) => return Err(err),
        }
    }
    let partial = partial_path(dest);
    if io.exists(&partial) {
        io.remove_file(&partial)?;
    }
    if let Err(err) = retry_copy(io, src, &partial) {
        let _ = io.remove_file(&partial);
        return Err(err);
    }
    if let Err(err) = retry_rename(io, &partial, dest) {
        let _ = io.remove_file(&partial);
        return Err(err);
    }
    Ok(())
}

pub fn deliver_recording(
    src: &Path,
    folders: &[SaveFolder],
    mut dest_for: impl FnMut(&Path) -> Result<PathBuf, String>,
    io: &mut impl PlacementIo,
) -> Result<Delivery, String> {
    let mut refused = Vec::new();
    let mut other_failures = Vec::new();
    for folder in folders {
        let dest = dest_for(&folder.path)?;
        match place_into(src, &dest, io) {
            Ok(()) => {
                return Ok(Delivery {
                    path: dest,
                    role: Some(folder.role),
                    refused,
                    other_failures,
                });
            }
            Err(err) if is_refusal(&err) => refused.push(folder.path.clone()),
            Err(_) => other_failures.push(folder.path.clone()),
        }
    }
    Ok(Delivery {
        path: src.to_path_buf(),
        role: None,
        refused,
        other_failures,
    })
}

pub fn delivery_notice(delivery: &Delivery, chosen: &Path) -> (String, String) {
    let path = delivery.path.display().to_string();
    let protection = if delivery.refused.is_empty() {
        String::new()
    } else {
        format!("\n\n{}", protection_note())
    };
    match delivery.role {
        Some(FolderRole::Chosen) => (
            "Recording saved".into(),
            format!("Saved to\n{path}"),
        ),
        Some(_) => (
            "Recording saved in another folder".into(),
            format!(
                "This app could not write to {}.\nThe recording was saved to\n{path}{protection}",
                chosen.display()
            ),
        ),
        None => (
            "Recording is still in the app folder".into(),
            format!(
                "This app could not write to {}, your Videos folder, or your Documents folder.\nThe recording is here:\n{path}\n\nOpen the folder to copy the file yourself, or pick another folder in Settings. This app will try again the next time it opens.{protection}",
                chosen.display()
            ),
        ),
    }
}

pub fn probe_writable(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!(
            "{} is not a folder on this computer.",
            folder.display()
        ));
    }
    let probe = folder.join(format!(".awr-write-test-{}", std::process::id()));
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(err) => Err(probe_failure_message(folder, &err)),
    }
}

pub fn probe_failure_message(folder: &Path, err: &io::Error) -> String {
    if is_refusal(err) {
        format!(
            "This app cannot write to {}.\n\n{}",
            folder.display(),
            protection_note()
        )
    } else {
        format!("This app cannot write to {}: {err}", folder.display())
    }
}

fn protection_note() -> &'static str {
    "Windows Security may be blocking this app from your Desktop, Documents, or Videos folder. To allow it, open Windows Security, then Virus & threat protection, then Ransomware protection, then Allow an app through Controlled folder access, and add Berry Workflow Recorder. You can also pick another folder in Settings."
}

fn is_cross_device(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(windows))]
    {
        err.raw_os_error() == Some(18)
    }
}

fn retry_rename(io: &mut impl PlacementIo, from: &Path, to: &Path) -> io::Result<()> {
    let mut last = None;
    for attempt in 0..PLACE_ATTEMPTS {
        match io.rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) if is_refusal(&err) && attempt + 1 < PLACE_ATTEMPTS => {
                last = Some(err);
                io.pause();
            }
            Err(err) => return Err(err),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("could not move the recording")))
}

fn retry_copy(io: &mut impl PlacementIo, from: &Path, to: &Path) -> io::Result<()> {
    let mut last = None;
    for attempt in 0..PLACE_ATTEMPTS {
        match io.copy(from, to) {
            Ok(()) => return Ok(()),
            Err(err) if is_refusal(&err) && attempt + 1 < PLACE_ATTEMPTS => {
                last = Some(err);
                io.pause();
            }
            Err(err) => return Err(err),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("could not copy the recording")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn scratch() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("awr-place-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct Script {
        same: HashSet<PathBuf>,
        deny_remaining: HashMap<PathBuf, u32>,
        cross_once: bool,
        log: Vec<String>,
        pauses: u32,
        files: HashSet<PathBuf>,
    }

    impl Script {
        fn new() -> Self {
            Self {
                same: HashSet::new(),
                deny_remaining: HashMap::new(),
                cross_once: false,
                log: Vec::new(),
                pauses: 0,
                files: HashSet::new(),
            }
        }

        fn hit(&mut self, path: &Path) -> io::Result<()> {
            let folder = path.parent().unwrap_or(path);
            if let Some(left) = self.deny_remaining.get_mut(folder) {
                if *left > 0 {
                    *left -= 1;
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
                }
            }
            Ok(())
        }
    }

    impl PlacementIo for Script {
        fn same_volume(&self, _src: &Path, dest_dir: &Path) -> bool {
            self.same.contains(dest_dir)
        }

        fn create_dir_all(&mut self, dir: &Path) -> io::Result<()> {
            self.log.push(format!("mkdir {}", dir.display()));
            Ok(())
        }

        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            let name = to.file_name().unwrap_or_default().to_string_lossy();
            self.log.push(format!("rename {name}"));
            let from_name = from.file_name().unwrap_or_default().to_string_lossy();
            if self.cross_once && !from_name.ends_with(".partial") {
                self.cross_once = false;
                return Err(io::Error::new(io::ErrorKind::CrossesDevices, "cross"));
            }
            self.hit(to)?;
            self.files.remove(from);
            self.files.insert(to.to_path_buf());
            Ok(())
        }

        fn copy(&mut self, _from: &Path, to: &Path) -> io::Result<()> {
            let name = to.file_name().unwrap_or_default().to_string_lossy();
            self.log.push(format!("copy {name}"));
            self.hit(to)?;
            self.files.insert(to.to_path_buf());
            Ok(())
        }

        fn remove_file(&mut self, path: &Path) -> io::Result<()> {
            self.files.remove(path);
            Ok(())
        }

        fn exists(&self, path: &Path) -> bool {
            self.files.contains(path)
        }

        fn pause(&mut self) {
            self.pauses += 1;
        }
    }

    fn name(folder: &Path) -> Result<PathBuf, String> {
        Ok(folder.join("WorkflowRecording-2026-12-04-1106.mp4"))
    }

    #[test]
    fn same_volume_renames_without_a_copy() {
        let src = PathBuf::from("/sessions/joined.mp4");
        let desktop = PathBuf::from("/drive/Desktop");
        let mut io = Script::new();
        io.same.insert(desktop.clone());
        let folders = fallback_folders(desktop.clone(), None, None);
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert_eq!(delivery.role, Some(FolderRole::Chosen));
        assert_eq!(
            delivery.path,
            desktop.join("WorkflowRecording-2026-12-04-1106.mp4")
        );
        assert!(io.log.iter().any(|line| line.starts_with("rename ")));
        assert!(io.log.iter().all(|line| !line.starts_with("copy ")));
    }

    #[test]
    fn other_volume_copies_to_a_partial_name_then_renames() {
        let src = PathBuf::from("/sessions/joined.mp4");
        let desktop = PathBuf::from("/other/Desktop");
        let mut io = Script::new();
        let folders = fallback_folders(desktop.clone(), None, None);
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert_eq!(delivery.role, Some(FolderRole::Chosen));
        assert!(io
            .log
            .iter()
            .any(|line| line == "copy WorkflowRecording-2026-12-04-1106.mp4.partial"));
        assert!(io
            .log
            .iter()
            .any(|line| line == "rename WorkflowRecording-2026-12-04-1106.mp4"));
        assert!(!delivery.path.ends_with(".partial"));
    }

    #[test]
    fn a_cross_device_rename_falls_through_to_a_copy() {
        let src = PathBuf::from("/sessions/joined.mp4");
        let desktop = PathBuf::from("/drive/Desktop");
        let mut io = Script::new();
        io.same.insert(desktop.clone());
        io.cross_once = true;
        let folders = fallback_folders(desktop, None, None);
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert_eq!(delivery.role, Some(FolderRole::Chosen));
        assert!(io.log.iter().any(|line| line.starts_with("copy ")));
    }

    #[test]
    fn transient_denial_is_retried_then_saved() {
        let src = PathBuf::from("/sessions/joined.mp4");
        let desktop = PathBuf::from("/drive/Desktop");
        let mut io = Script::new();
        io.same.insert(desktop.clone());
        io.deny_remaining.insert(desktop.clone(), 3);
        let folders = fallback_folders(desktop, None, None);
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert_eq!(delivery.role, Some(FolderRole::Chosen));
        assert_eq!(io.pauses, 3);
        assert!(delivery.refused.is_empty());
    }

    #[test]
    fn access_denied_falls_back_to_videos_then_documents() {
        let src = PathBuf::from("/sessions/20261204-110633/joined.mp4");
        let desktop = PathBuf::from("/drive/Desktop");
        let videos = PathBuf::from("/drive/Videos");
        let documents = PathBuf::from("/drive/Documents");
        let mut io = Script::new();
        io.same.insert(desktop.clone());
        io.deny_remaining.insert(desktop.clone(), 20);
        io.deny_remaining.insert(videos.clone(), 20);
        let folders = fallback_folders(
            desktop.clone(),
            Some(videos.clone()),
            Some(documents.clone()),
        );
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert_eq!(delivery.role, Some(FolderRole::Documents));
        assert_eq!(
            delivery.path,
            documents.join("WorkflowRecording-2026-12-04-1106.mp4")
        );
        assert_eq!(delivery.refused, vec![desktop.clone(), videos]);
        let (title, body) = delivery_notice(&delivery, &desktop);
        assert_eq!(title, "Recording saved in another folder");
        assert!(body.contains(
            &documents
                .join("WorkflowRecording-2026-12-04-1106.mp4")
                .display()
                .to_string()
        ));
        assert!(body.contains("Controlled folder access"));
        assert!(body.contains(&desktop.display().to_string()));
    }

    #[test]
    fn videos_is_used_when_only_the_chosen_folder_refuses() {
        let src = PathBuf::from("/sessions/joined.mp4");
        let desktop = PathBuf::from("/drive/Desktop");
        let videos = PathBuf::from("/drive/Videos");
        let mut io = Script::new();
        io.deny_remaining.insert(desktop.clone(), 20);
        let folders = fallback_folders(desktop.clone(), Some(videos.clone()), None);
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert_eq!(delivery.role, Some(FolderRole::Videos));
        assert!(delivery.path.starts_with(&videos));
        assert!(io
            .log
            .iter()
            .any(|line| line.contains("Videos") || line.contains(".partial")));
    }

    #[test]
    fn every_folder_refusing_keeps_the_session_file() {
        let src = PathBuf::from("/sessions/20261204-110633/joined.mp4");
        let desktop = PathBuf::from("/drive/Desktop");
        let videos = PathBuf::from("/drive/Videos");
        let documents = PathBuf::from("/drive/Documents");
        let mut io = Script::new();
        for folder in [&desktop, &videos, &documents] {
            io.deny_remaining.insert(folder.clone(), 20);
        }
        let folders = fallback_folders(desktop.clone(), Some(videos), Some(documents));
        let delivery = deliver_recording(&src, &folders, name, &mut io).unwrap();
        assert!(delivery.kept_in_session());
        assert_eq!(delivery.path, src);
        assert_eq!(delivery.refused.len(), 3);
        let (title, body) = delivery_notice(&delivery, &desktop);
        assert_eq!(title, "Recording is still in the app folder");
        assert!(body.contains(&src.display().to_string()));
        assert!(body.contains("try again"));
        assert!(body.contains("Controlled folder access"));
    }

    #[test]
    fn a_chosen_folder_that_matches_videos_is_not_tried_twice() {
        let desktop = PathBuf::from("/drive/Videos");
        let documents = PathBuf::from("/drive/Documents");
        let folders = fallback_folders(
            desktop.clone(),
            Some(desktop.clone()),
            Some(documents.clone()),
        );
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].role, FolderRole::Chosen);
        assert_eq!(folders[1].role, FolderRole::Documents);
        assert_eq!(folders[1].path, documents);
    }

    #[test]
    fn refusal_codes_cover_access_denied_and_sharing_locks() {
        assert!(is_refusal(&io::Error::new(
            io::ErrorKind::PermissionDenied,
            "no"
        )));
        assert!(is_refusal(&io::Error::from_raw_os_error(5)));
        assert!(is_refusal(&io::Error::from_raw_os_error(32)));
        assert!(is_refusal(&io::Error::from_raw_os_error(33)));
        assert!(!is_refusal(&io::Error::new(
            io::ErrorKind::NotFound,
            "missing"
        )));
    }

    #[test]
    fn paths_on_one_disk_count_as_the_same_volume() {
        let root = scratch();
        let src = root.join("sessions").join("joined.mp4");
        let dest = root.join("Desktop");
        assert!(same_volume(&src, &dest));
    }

    #[test]
    fn probe_writes_and_removes_a_temp_file() {
        let dir = scratch();
        probe_writable(&dir).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert!(leftovers.is_empty());
        let file = dir.join("not-a-folder");
        std::fs::write(&file, b"x").unwrap();
        assert!(probe_writable(&file).is_err());
        let message = probe_failure_message(
            &dir,
            &io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert!(message.contains("Controlled folder access"));
        assert!(message.contains(&dir.display().to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_successful_save_notice_names_the_file() {
        let dest = PathBuf::from("/drive/Desktop/WorkflowRecording-2026-12-04-1106.mp4");
        let delivery = Delivery {
            path: dest.clone(),
            role: Some(FolderRole::Chosen),
            refused: Vec::new(),
            other_failures: Vec::new(),
        };
        let (title, body) = delivery_notice(&delivery, Path::new("/drive/Desktop"));
        assert_eq!(title, "Recording saved");
        assert!(body.contains(&dest.display().to_string()));
        assert!(!body.contains("Controlled folder access"));
    }
}
