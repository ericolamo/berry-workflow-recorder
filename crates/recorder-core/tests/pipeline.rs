//! Round-trip the compositor through a local FFmpeg: two displays, two segments, one file.
//!
//! Skips only when the `ffmpeg` binary is not installed. CI installs it.

use recorder_core::{
    concat_args, concat_script, encode_segment_args, layout_monitors, parse_frame_count,
    render_frame, EncodeSettings, FramePixels, MonitorInput, OutputLimits,
};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn ffmpeg() -> Option<String> {
    let ok = Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match ok {
        Ok(status) if status.success() => Some("ffmpeg".into()),
        _ => None,
    }
}

fn scratch() -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("awr-pipe-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for pixel in buf.as_chunks_mut::<4>().0 {
        *pixel = rgba;
    }
    buf
}

fn settings() -> EncodeSettings {
    EncodeSettings {
        framerate: "1".into(),
        crf: 28,
        preset: "ultrafast".into(),
        tune: Some("stillimage".into()),
    }
}

fn encode_segment(bin: &str, layout: &recorder_core::Layout, frames: &[Vec<u8>], output: &Path) {
    let args = encode_segment_args(
        layout.canvas_width,
        layout.canvas_height,
        layout.output_width,
        layout.output_height,
        output,
        &settings(),
    );
    let mut child = Command::new(bin)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        for frame in frames {
            stdin.write_all(frame).unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "encode failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn composited_segments_join_into_one_playable_file() {
    let Some(bin) = ffmpeg() else {
        eprintln!("skipping ffmpeg pipeline test: ffmpeg is not installed");
        return;
    };

    let monitors = vec![
        MonitorInput {
            id: "left".into(),
            origin_x: 0,
            origin_y: 0,
            origin_width: 8,
            origin_height: 8,
            pixel_width: 8,
            pixel_height: 8,
        },
        MonitorInput {
            id: "right".into(),
            origin_x: 8,
            origin_y: 0,
            origin_width: 8,
            origin_height: 8,
            pixel_width: 8,
            pixel_height: 8,
        },
    ];
    let layout = layout_monitors(&monitors, OutputLimits::default()).unwrap();
    assert_eq!((layout.canvas_width, layout.canvas_height), (16, 8));
    assert_eq!((layout.output_width, layout.output_height), (16, 8));

    let red = solid(8, 8, [230, 10, 10, 255]);
    let blue = solid(8, 8, [10, 10, 230, 255]);
    let frame = render_frame(
        &layout,
        &[
            FramePixels {
                id: "left",
                width: 8,
                height: 8,
                rgba: &red,
            },
            FramePixels {
                id: "right",
                width: 8,
                height: 8,
                rgba: &blue,
            },
        ],
    )
    .unwrap();

    let dir = scratch();
    let first = dir.join("seg-0001.mp4");
    let second = dir.join("seg-0002.mp4");
    encode_segment(&bin, &layout, &[frame.clone(), frame.clone()], &first);
    encode_segment(&bin, &layout, &[frame.clone(), frame.clone()], &second);

    let script = concat_script(&["seg-0001.mp4", "seg-0002.mp4"]).unwrap();
    let list = dir.join("list.txt");
    std::fs::write(&list, script).unwrap();
    let joined = dir.join("joined.mp4");
    let concat = concat_args(&list, &joined);
    let status = Command::new(&bin)
        .args(&concat)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "concat failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let decoded = Command::new(&bin)
        .args([
            "-hide_banner",
            "-nostdin",
            "-i",
            joined.to_str().unwrap(),
            "-f",
            "null",
            "-",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&decoded.stderr);
    let frames = parse_frame_count(&stderr).unwrap_or(0);
    assert!(frames >= 4, "expected at least 4 frames, stderr:\n{stderr}");

    let raw = Command::new(&bin)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-i",
            joined.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    assert_eq!(raw.stdout.len(), 16 * 8 * 3);
    let left = &raw.stdout[0..3];
    let right_index = (8 * 3) as usize;
    let right = &raw.stdout[right_index..right_index + 3];
    assert!(
        left[0] > 150 && left[1] < 80 && left[2] < 80,
        "left {left:?}"
    );
    assert!(
        right[2] > 150 && right[0] < 80 && right[1] < 80,
        "right {right:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
