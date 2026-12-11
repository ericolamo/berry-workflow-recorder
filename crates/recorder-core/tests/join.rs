//! 29 mixed segments, including pieces that must be skipped. The filter graph
//! is a file, not a command-line argument.

use recorder_core::{
    concat_pad_script_args, duration_is_acceptable, duration_probe_args, encode_segment_args,
    join_plan, pad_filter_graph, parse_media_duration, segment_fault, EncodeSettings, JoinPlan,
    SegmentFault,
};
use std::io::Write;
use std::path::{Path, PathBuf};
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

fn scratch() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("awr-join-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn encode_settings() -> EncodeSettings {
    EncodeSettings {
        framerate: "10".into(),
        crf: 30,
        preset: "ultrafast".into(),
        tune: Some("stillimage".into()),
    }
}

fn box_of(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()) as u32;
    let mut out = size.to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn encode(bin: &str, width: u32, height: u32, output: &Path) {
    let args = encode_segment_args(width, height, width, height, output, &encode_settings());
    let mut child = Command::new(bin)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pixel = [20u8, 80, 200, 255];
    let mut frame = vec![0u8; (width * height * 4) as usize];
    for px in frame.as_chunks_mut::<4>().0 {
        *px = pixel;
    }
    for _ in 0..4 {
        child.stdin.as_mut().unwrap().write_all(&frame).unwrap();
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn odd_canvas_is_even_and_twenty_nine_segments_join_from_a_script() {
    let sizes = [(1921u32, 833u32), (16, 16), (64, 32)];
    let JoinPlan::Pad { width, height } = join_plan(&sizes) else {
        panic!("mixed sizes pad");
    };
    assert_eq!((width, height), (1922, 834));

    let Some(bin) = ffmpeg() else {
        eprintln!("skipping join test: ffmpeg is not installed");
        return;
    };
    let dir = scratch();
    let mut good = Vec::new();
    for index in 0..29 {
        let (w, h) = match index % 3 {
            0 => (16, 16),
            1 => (64, 32),
            _ => (48, 32),
        };
        let path = dir.join(format!("seg-{index:04}.mp4"));
        encode(&bin, w, h, &path);
        assert!(segment_fault(&path).is_none(), "{path:?}");
        good.push(path);
    }
    let empty = dir.join("empty.mp4");
    std::fs::write(&empty, b"").unwrap();
    assert_eq!(segment_fault(&empty), Some(SegmentFault::Empty));
    let partial = dir.join("partial.mp4");
    std::fs::write(&partial, b"\x00\x00\x00\x18ftypisom").unwrap();
    assert_eq!(segment_fault(&partial), Some(SegmentFault::Unfinished));
    let audio = dir.join("audio.mp4");
    let mut audio_bytes = box_of(b"ftyp", b"isom");
    audio_bytes.extend(box_of(b"moov", b"mp4a"));
    std::fs::write(&audio, &audio_bytes).unwrap();
    assert_eq!(segment_fault(&audio), Some(SegmentFault::NoVideo));

    let joined = dir.join("joined.mp4");
    let script = dir.join("filter-graph.txt");
    let graph = pad_filter_graph(good.len(), 64, 32);
    assert!(graph.contains("concat=n=29"));
    std::fs::write(&script, &graph).unwrap();
    let args = concat_pad_script_args(&script, &good, &joined, &encode_settings());
    assert!(!args.iter().any(|arg| arg == "-filter_complex" || arg.contains("setsar=")));
    let status = Command::new(&bin)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let probe = Command::new(&bin)
        .args(duration_probe_args(&joined))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&probe.stderr);
    let duration = parse_media_duration(&stderr).unwrap_or(0.0);
    let parts = vec![0.4; good.len()];
    assert!(
        duration_is_acceptable(duration, &parts),
        "joined {duration}s from {} pieces\n{stderr}",
        good.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
