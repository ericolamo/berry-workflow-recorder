//! Argument lists for the bundled FFmpeg. Every path is a local file.
//! Nothing here is a URL, and every encode command drops audio.

use crate::CAPTURE_FPS;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeSettings {
    /// FFmpeg framerate token, such as `1` or `1/2`.
    pub framerate: String,
    pub crf: u32,
    pub preset: String,
    pub tune: Option<String>,
}

impl EncodeSettings {
    /// H.264, CRF 30, medium preset. `stillimage` keeps text from being
    /// smoothed away on screens that barely change. H.265 is not used: browser
    /// based AI tools accept H.264 much more reliably.
    pub fn production() -> Self {
        Self::with_framerate(CAPTURE_FPS.to_string())
    }

    pub fn with_framerate(framerate: impl Into<String>) -> Self {
        Self {
            framerate: framerate.into(),
            crf: 30,
            preset: "medium".into(),
            tune: Some("stillimage".into()),
        }
    }
}

/// Encode raw RGBA frames from stdin into one segment file.
pub fn encode_segment_args(
    canvas_width: u32,
    canvas_height: u32,
    output_width: u32,
    output_height: u32,
    output: &Path,
    settings: &EncodeSettings,
) -> Vec<String> {
    // The pipe carries the raw frame. libx264 needs even output. An odd
    // native frame is padded by one black pixel so Windows keeps every
    // captured pixel. A real resize still scales to the chosen even size.
    let even_width = even_side(output_width);
    let even_height = even_side(output_height);
    let native_odd = canvas_width == output_width
        && canvas_height == output_height
        && (canvas_width % 2 == 1 || canvas_height % 2 == 1);
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pixel_format".into(),
        "rgba".into(),
        "-video_size".into(),
        format!("{canvas_width}x{canvas_height}"),
        "-framerate".into(),
        settings.framerate.clone(),
        "-i".into(),
        "pipe:0".into(),
        "-vf".into(),
        if canvas_width == even_width && canvas_height == even_height {
            "format=yuv420p".into()
        } else if native_odd {
            format!("pad={even_width}:{even_height}:0:0:black,format=yuv420p")
        } else {
            format!("scale={even_width}:{even_height}:flags=lanczos,format=yuv420p")
        },
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        settings.preset.clone(),
    ];
    if let Some(tune) = &settings.tune {
        args.push("-tune".into());
        args.push(tune.clone());
    }
    args.extend([
        "-crf".into(),
        settings.crf.to_string(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-movflags".into(),
        "+frag_keyframe+empty_moov+default_base_moof".into(),
        "-profile:v".into(),
        "high".into(),
        "-g".into(),
        "30".into(),
        "-r".into(),
        settings.framerate.clone(),
        "-an".into(),
        output.display().to_string(),
    ]);
    args
}

/// Join finalized segments without re-encoding. `list_file` is an ffconcat script.
/// Use this only when every segment has the same frame size.
pub fn concat_args(list_file: &Path, output: &Path) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        list_file.display().to_string(),
        "-c".into(),
        "copy".into(),
        "-movflags".into(),
        "+faststart".into(),
        "-an".into(),
        output.display().to_string(),
    ]
}

/// How many segments to scale in one filter graph. A larger graph is split
/// into batches and those batches are joined afterwards.
pub const JOIN_BATCH: usize = 8;

/// Even dimension, at least 2. H.264 rejects an odd width or height.
pub fn even_side(value: u32) -> u32 {
    let value = value.max(2);
    if value % 2 == 0 {
        value
    } else {
        value + 1
    }
}

/// Filter graph text. This is written to a file and passed with
/// `-filter_complex_script`, never as a command-line argument.
pub fn pad_filter_graph(count: usize, width: u32, height: u32) -> String {
    let width = even_side(width);
    let height = even_side(height);
    let mut filter = String::new();
    let mut labels = String::new();
    for index in 0..count {
        filter.push_str(&format!(
            "[{index}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1[v{index}];"
        ));
        labels.push_str(&format!("[v{index}]"));
    }
    filter.push_str(&format!("{labels}concat=n={count}:v=1:a=0[out]"));
    filter
}

/// Scale each segment to fit inside the session's largest frame and pad the
/// rest with black, then re-encode. The graph lives in `script`.
pub fn concat_pad_script_args(
    script: &Path,
    inputs: &[impl AsRef<Path>],
    output: &Path,
    settings: &EncodeSettings,
) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
    ];
    for input in inputs {
        args.push("-i".into());
        args.push(input.as_ref().display().to_string());
    }
    args.extend([
        "-filter_complex_script".into(),
        script.display().to_string(),
        "-map".into(),
        "[out]".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        settings.preset.clone(),
    ]);
    if let Some(tune) = &settings.tune {
        args.push("-tune".into());
        args.push(tune.clone());
    }
    args.extend([
        "-crf".into(),
        settings.crf.to_string(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-an".into(),
        output.display().to_string(),
    ]);
    args
}

/// Re-encode one segment onto the common canvas. Used when a combined graph
/// still fails, so one bad piece does not have to be in the graph.
pub fn normalize_segment_args(
    input: &Path,
    output: &Path,
    width: u32,
    height: u32,
    settings: &EncodeSettings,
) -> Vec<String> {
    let width = even_side(width);
    let height = even_side(height);
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
        "-i".into(),
        input.display().to_string(),
        "-vf".into(),
        format!(
            "scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1,format=yuv420p"
        ),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        settings.preset.clone(),
    ];
    if let Some(tune) = &settings.tune {
        args.push("-tune".into());
        args.push(tune.clone());
    }
    args.extend([
        "-crf".into(),
        settings.crf.to_string(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-an".into(),
        output.display().to_string(),
    ]);
    args
}

/// Print the container duration and exit without decoding the whole file.
pub fn duration_probe_args(input: &Path) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-i".into(),
        input.display().to_string(),
    ]
}

/// `Duration: HH:MM:SS.xx` from FFmpeg's header dump.
pub fn parse_media_duration(text: &str) -> Option<f64> {
    for line in text.split(['\n', '\r']) {
        let Some(rest) = line.trim().strip_prefix("Duration:") else {
            continue;
        };
        let Some(token) = rest.trim().split([',', ' ']).next() else {
            continue;
        };
        let mut parts = token.split(':');
        let Ok(hours) = parts.next().unwrap_or("").parse::<f64>() else {
            continue;
        };
        let Ok(minutes) = parts.next().unwrap_or("").parse::<f64>() else {
            continue;
        };
        let Ok(seconds) = parts.next().unwrap_or("").parse::<f64>() else {
            continue;
        };
        return Some(hours * 3600.0 + minutes * 60.0 + seconds);
    }
    None
}

/// The joined file must be longer than nothing and close to the pieces that
/// went into it. A zero-length file, or one that dropped most of the session,
/// is not saved over the pieces.
pub fn duration_is_acceptable(output_secs: f64, part_secs: &[f64]) -> bool {
    if output_secs <= 0.0 {
        return false;
    }
    let sum: f64 = part_secs.iter().copied().filter(|value| *value > 0.0).sum();
    if sum <= 0.0 {
        return true;
    }
    let slack = (sum * 0.02).max(2.0);
    (output_secs - sum).abs() <= slack
}

/// Same-size join tries a stream copy, then a re-encode with scale and format.
/// Stop only when both have failed.
pub fn next_join_strategy(failed: &[&str]) -> Option<&'static str> {
    for name in ["copy", "reencode"] {
        if !failed.contains(&name) {
            return Some(name);
        }
    }
    None
}

/// Re-encode one segment with the filters the narrow sidecar has always had.
pub fn reencode_scale_args(
    input: &Path,
    output: &Path,
    width: u32,
    height: u32,
    settings: &EncodeSettings,
) -> Vec<String> {
    let width = even_side(width);
    let height = even_side(height);
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
        "-i".into(),
        input.display().to_string(),
        "-vf".into(),
        format!("scale={width}:{height}:flags=lanczos,format=yuv420p"),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        settings.preset.clone(),
    ];
    if let Some(tune) = &settings.tune {
        args.push("-tune".into());
        args.push(tune.clone());
    }
    args.extend([
        "-crf".into(),
        settings.crf.to_string(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-an".into(),
        output.display().to_string(),
    ]);
    args
}

pub fn join_batches<T: Clone>(items: &[T], size: usize) -> Vec<Vec<T>> {
    let size = size.max(1);
    items.chunks(size).map(|chunk| chunk.to_vec()).collect()
}

/// The dialog used to keep the last 500 characters of stderr, which landed in
/// the middle of `Failed to set value '<the whole graph>'`. Return a short line.
pub fn ffmpeg_error_summary(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let line = lines
        .iter()
        .rev()
        .find(|line| line.contains("for option"))
        .or_else(|| {
            lines
                .iter()
                .rev()
                .find(|line| line.contains("Error parsing") || line.starts_with("Error "))
        })
        .copied()
        .unwrap_or("encoder failed");
    if let Some(rest) = line.split("for option").nth(1) {
        return format!("could not apply the filter graph (for option{rest})");
    }
    line.chars().take(240).collect()
}

/// Decode a tenth of a second. A segment that died mid-write fails this.
pub fn probe_args(input: &Path) -> Vec<String> {
    vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-i".into(),
        input.display().to_string(),
        "-t".into(),
        "0.1".into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

/// Last `frame=N` progress value from FFmpeg's stderr. Lines may be `\r` separated.
pub fn parse_frame_count(text: &str) -> Option<u32> {
    let mut last = None;
    for line in text.split(['\n', '\r']) {
        let Some(idx) = line.find("frame=") else {
            continue;
        };
        let rest = line[idx + "frame=".len()..].trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(value) = digits.parse() {
            last = Some(value);
        }
    }
    last
}

#[cfg(test)]
fn args_contain_no_url(args: &[String]) -> bool {
    args.iter().all(|arg| !arg.contains("://"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn unicode_paths_stay_one_argument_and_out_of_the_concat_list() {
        let path = Path::new(
            r"C:\Users\王小明 O'Brien\AppData\Local\Berry Workflow Recorder\sessions\x\seg-0001.mp4",
        );
        let encode = encode_segment_args(16, 16, 16, 16, path, &EncodeSettings::production());
        assert_eq!(encode.iter().filter(|arg| arg.contains("王小明")).count(), 1);
        let script = concat_pad_script_args(
            Path::new(r"C:\Users\王小明 O'Brien\filter-graph.txt"),
            &[path],
            Path::new(r"C:\Users\王小明 O'Brien\joined.mp4"),
            &EncodeSettings::production(),
        );
        assert!(script.iter().any(|arg| arg.contains("O'Brien") && arg.contains("王")));
        let list = crate::concat_script(&["seg-0001.mp4"]).unwrap();
        assert!(!list.contains('王'));
        assert!(!list.contains("O'Brien"));
    }

    #[test]
    fn encode_args_are_local_h264_without_audio() {
        let args = encode_segment_args(
            5440,
            2560,
            3840,
            1806,
            Path::new("seg-0001.mp4"),
            &EncodeSettings::production(),
        );
        let joined = args.join(" ");
        assert!(joined.contains("rawvideo"));
        assert!(joined.contains("pipe:0"));
        assert!(joined.contains("libx264"));
        assert!(joined.contains("-an"));
        assert!(joined.contains("-nostdin"));
        assert!(joined.contains("format=yuv420p"));
        assert!(joined.contains("+frag_keyframe+empty_moov+default_base_moof"));
        assert!(joined.contains("-crf 30"));
        assert!(joined.contains("-preset medium"));
        assert!(joined.contains("5440x2560"));
        assert!(args_contain_no_url(&args));
        assert!(!joined.contains("avfoundation"));
        assert!(!joined.contains("dshow"));
        let even = encode_segment_args(
            1920,
            1080,
            1920,
            1080,
            Path::new("seg.mp4"),
            &EncodeSettings::production(),
        );
        assert!(even.iter().any(|arg| arg == "format=yuv420p"));
        assert!(!even.iter().any(|arg| arg.contains("scale=")));
        let odd = encode_segment_args(
            1921,
            1080,
            1921,
            1080,
            Path::new("seg.mp4"),
            &EncodeSettings::production(),
        );
        assert!(odd.iter().any(|arg| arg.contains("pad=1922:1080")));
        assert!(!odd.iter().any(|arg| arg.contains("scale=")));
    }

    #[test]
    fn concat_and_probe_are_local_copies() {
        let concat = concat_args(Path::new("list.txt"), Path::new("out.mp4"));
        let probe = probe_args(Path::new("seg-0001.mp4"));
        assert!(concat.join(" ").contains("-c copy"));
        assert!(concat.join(" ").contains("+faststart"));
        assert!(concat.join(" ").contains("-an"));
        assert!(args_contain_no_url(&concat));
        assert!(args_contain_no_url(&probe));
        assert!(probe.join(" ").contains("-f null"));
    }

    #[test]
    fn pad_graph_is_a_file_and_odd_sides_become_even() {
        let graph = pad_filter_graph(29, 1921, 833);
        assert!(graph.contains("scale=1922:834"));
        assert!(graph.contains("concat=n=29"));
        for name in ["scale=", "pad=", "setsar=", "concat="] {
            assert!(graph.contains(name), "{name}");
        }
        for extra in ["overlay=", "crop=", "hstack=", "format="] {
            assert!(!graph.contains(extra), "{extra}");
        }
        assert!(graph.contains("[28:v]"));
        let args = concat_pad_script_args(
            Path::new("filter-graph.txt"),
            &(0..29)
                .map(|_| Path::new("seg.mp4").to_path_buf())
                .collect::<Vec<_>>(),
            Path::new("joined.mp4"),
            &EncodeSettings::production(),
        );
        assert!(args.iter().any(|arg| arg == "-filter_complex_script"));
        assert!(!args.iter().any(|arg| arg == "-filter_complex"));
        assert!(!args.iter().any(|arg| arg.contains("concat=n=")));
        assert!(args_contain_no_url(&args));
        assert_eq!(join_batches(&[1, 2, 3, 4, 5], JOIN_BATCH).len(), 1);
        assert_eq!(join_batches(&(0..29).collect::<Vec<_>>(), JOIN_BATCH).len(), 4);
    }

    #[test]
    fn duration_check_rejects_an_empty_join() {
        assert!(!duration_is_acceptable(0.0, &[1.0, 1.0]));
        assert!(duration_is_acceptable(2.0, &[1.0, 1.0]));
        assert!(!duration_is_acceptable(0.2, &[10.0, 10.0]));
        assert!(!duration_is_acceptable(5.0, &[4.0, 4.0]));
        assert_eq!(next_join_strategy(&[]), Some("copy"));
        assert_eq!(next_join_strategy(&["copy"]), Some("reencode"));
        assert_eq!(next_join_strategy(&["copy", "reencode"]), None);
        assert_eq!(
            parse_media_duration("Input #0, mov\n  Duration: 00:00:01.50, start: 0.000000\n"),
            Some(1.5)
        );
    }

    #[test]
    fn error_summary_does_not_start_mid_graph() {
        let graph = pad_filter_graph(29, 1920, 832);
        let stderr = format!(
            "Failed to set value '{graph}' for option 'filter_complex': Invalid argument\nError parsing global options: Invalid argument\n"
        );
        let tail: String = stderr.chars().rev().take(500).collect::<String>().chars().rev().collect();
        assert!(tail.contains("ar=1[v26]"), "{tail}");
        let summary = ffmpeg_error_summary(&stderr);
        assert!(summary.contains("filter_complex"));
        assert!(!summary.contains("scale="));
        assert!(!summary.starts_with("ar=1"));
    }

    #[test]
    fn frame_count_parser_reads_carriage_returns() {
        let text = "frame=    1 fps=1.0\rframe=    4 fps=1.0 q=-1.0 Lsize=12kB\n";
        assert_eq!(parse_frame_count(text), Some(4));
        assert_eq!(parse_frame_count("no frames here"), None);
    }
}
