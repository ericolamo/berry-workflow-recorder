//! A scripted desk: three panels, then one, then three again with new handles.
//! The joined file is the largest canvas, with the smaller segment padded.

use recorder_core::{
    concat_pad_script_args, encode_segment_args, join_plan, pad_filter_graph, simulate_hotplug,
    EncodeSettings, JoinPlan, Resolution, SimStep,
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
    let dir = std::env::temp_dir().join(format!("awr-hotplug-{}-{nanos}", std::process::id()));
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

#[test]
fn scripted_hotplug_joins_to_the_largest_canvas() {
    let Some(bin) = ffmpeg() else {
        eprintln!("skipping hotplug join test: ffmpeg is not installed");
        return;
    };

    let three = |handles: [&str; 3]| {
        recorder_core::SimStep::Topology(vec![
            panel("Left", handles[0], 0, 0, 32, 64),
            panel("Center", handles[1], 32, 16, 64, 32),
            panel("Right", handles[2], 96, 0, 32, 64),
        ])
    };
    let steps = vec![
        three(["a", "b", "c"]),
        SimStep::Frame { all_black: false },
        SimStep::Topology(vec![panel("Center", "only", 32, 16, 64, 32)]),
        SimStep::Frame { all_black: false },
        three(["x", "y", "z"]),
        SimStep::Frame { all_black: false },
    ];
    let segments = simulate_hotplug(&steps, &[], Resolution::Native);
    assert_eq!(segments.len(), 3);
    assert_eq!(segments[0].width, segments[2].width);
    assert!(segments[1].width < segments[0].width);
    let sizes: Vec<(u32, u32)> = segments.iter().map(|s| (s.width, s.height)).collect();
    let JoinPlan::Pad { width, height } = join_plan(&sizes) else {
        panic!("mixed canvases must be padded, not copied");
    };
    assert_eq!((width, height), (segments[0].width, segments[0].height));

    let dir = scratch();
    let colors = [
        [220u8, 20, 20, 255],
        [20, 20, 220, 255],
        [20, 200, 20, 255],
    ];
    let mut paths = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        let path = dir.join(format!("seg-{index}.mp4"));
        let frame = solid(segment.width, segment.height, colors[index]);
        encode_raw(&bin, segment.width, segment.height, &frame, &path);
        paths.push(path);
    }
    let joined = dir.join("joined.mp4");
    let script = dir.join("filter-graph.txt");
    std::fs::write(&script, pad_filter_graph(paths.len(), width, height)).unwrap();
    let args = concat_pad_script_args(&script, &paths, &joined, &encode_settings());
    assert!(args.iter().any(|arg| arg == "-filter_complex_script"));
    assert!(!args.iter().any(|arg| arg.contains("concat=n=")));
    let status = Command::new(&bin)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "pad concat failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );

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
    assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
    assert_eq!(raw.stdout.len(), width as usize * height as usize * 3);
    let _ = std::fs::remove_dir_all(&dir);
}

fn panel(
    name: &str,
    handle: &str,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> recorder_core::DisplayDesc {
    recorder_core::DisplayDesc {
        name: name.into(),
        handle: handle.into(),
        origin_x: x,
        origin_y: y,
        origin_width: w,
        origin_height: h,
        pixel_width: w,
        pixel_height: h,
    }
}

fn encode_settings() -> EncodeSettings {
    EncodeSettings {
        framerate: "1".into(),
        crf: 28,
        preset: "ultrafast".into(),
        tune: Some("stillimage".into()),
    }
}

fn encode_raw(bin: &str, width: u32, height: u32, frame: &[u8], output: &Path) {
    let args = encode_segment_args(width, height, width, height, output, &encode_settings());
    let mut child = Command::new(bin)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(frame).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "encode failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
