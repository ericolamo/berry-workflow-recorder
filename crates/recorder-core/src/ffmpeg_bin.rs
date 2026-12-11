//! Where the app looks for the bundled FFmpeg binary. Search only, no download.

use std::path::{Path, PathBuf};

pub fn ffmpeg_file_name(target_triple: &str) -> String {
    if target_triple.contains("windows") {
        format!("ffmpeg-{target_triple}.exe")
    } else {
        format!("ffmpeg-{target_triple}")
    }
}

/// First existing file among the sidecar next to the app, a plain `ffmpeg`
/// name next to the app, and an optional dev directory.
pub fn resolve_ffmpeg(
    current_exe: &Path,
    target_triple: &str,
    dev_bin_dir: Option<&Path>,
    explicit: Option<&Path>,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = explicit {
        candidates.push(path.to_path_buf());
    }
    if let Some(dir) = current_exe.parent() {
        candidates.push(dir.join(ffmpeg_file_name(target_triple)));
        let plain = if target_triple.contains("windows") {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        candidates.push(dir.join(plain));
    }
    if let Some(dir) = dev_bin_dir {
        candidates.push(dir.join(ffmpeg_file_name(target_triple)));
    }
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("awr-ffmpeg-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn windows_sidecar_name_keeps_the_rust_triple() {
        assert_eq!(
            ffmpeg_file_name("x86_64-pc-windows-msvc"),
            "ffmpeg-x86_64-pc-windows-msvc.exe"
        );
        assert_eq!(
            ffmpeg_file_name("aarch64-apple-darwin"),
            "ffmpeg-aarch64-apple-darwin"
        );
    }

    #[test]
    fn resolver_prefers_the_file_next_to_the_app() {
        let dir = scratch();
        let exe = dir.join("AI Workflow Recorder.exe");
        fs::write(&exe, b"app").unwrap();
        let sidecar = dir.join("ffmpeg-x86_64-pc-windows-msvc.exe");
        fs::write(&sidecar, b"ffmpeg").unwrap();
        let found = resolve_ffmpeg(&exe, "x86_64-pc-windows-msvc", None, None).unwrap();
        assert_eq!(found, sidecar);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolver_uses_the_dev_directory_and_an_explicit_override() {
        let dir = scratch();
        let exe = dir.join("app");
        fs::write(&exe, b"app").unwrap();
        let dev = dir.join("binaries");
        fs::create_dir_all(&dev).unwrap();
        let bundled = dev.join("ffmpeg-aarch64-apple-darwin");
        fs::write(&bundled, b"ffmpeg").unwrap();
        let found = resolve_ffmpeg(&exe, "aarch64-apple-darwin", Some(&dev), None).unwrap();
        assert_eq!(found, bundled);

        let override_path = dir.join("other-ffmpeg");
        fs::write(&override_path, b"ffmpeg").unwrap();
        let found = resolve_ffmpeg(
            &exe,
            "aarch64-apple-darwin",
            Some(&dev),
            Some(&override_path),
        )
        .unwrap();
        assert_eq!(found, override_path);
        let _ = fs::remove_dir_all(&dir);
    }
}
