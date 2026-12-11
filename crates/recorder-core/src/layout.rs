//! Turn the OS display arrangement into one canvas.
//!
//! Coordinates may be negative (a monitor to the left of the primary) and
//! displays may be portrait, landscape, or a mix. Gaps and the unused part of
//! the bounding box stay black because the canvas is the bounding rectangle
//! and only the display rectangles are filled.
//!
//! macOS reports arrangement in points while a capture is in pixels. Each
//! display is placed in pixel space using its own scale. Displays whose edges
//! touch in the OS arrangement are snapped so a Retina monitor and a 1x
//! monitor do not get a seam or an overlap between them.

use serde::{Deserialize, Serialize};

/// How far apart two arrangement edges can be and still count as touching.
pub const ADJACENCY_TOLERANCE_PX: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInput {
    pub id: String,
    /// Origin in OS arrangement units. Negative when the display sits left of
    /// or above the primary.
    pub origin_x: i32,
    pub origin_y: i32,
    pub origin_width: u32,
    pub origin_height: u32,
    /// Size of the captured frame in pixels.
    pub pixel_width: u32,
    pub pixel_height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimits {
    pub max_width: u32,
    pub max_height: u32,
}

impl Default for OutputLimits {
    fn default() -> Self {
        Self {
            max_width: crate::MAX_OUTPUT_WIDTH,
            max_height: crate::MAX_OUTPUT_HEIGHT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedMonitor {
    pub id: String,
    pub canvas_x: u32,
    pub canvas_y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    /// Full composited frame before the encoder scales it down. Always even.
    pub canvas_width: u32,
    pub canvas_height: u32,
    /// Size written into the H.264 file. Always even, never larger than the limits.
    pub output_width: u32,
    pub output_height: u32,
    pub monitors: Vec<PlacedMonitor>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LayoutError {
    #[error("no displays are connected")]
    NoDisplays,
    #[error("a display reported an empty size")]
    EmptyDisplay,
}

#[derive(Clone)]
struct Draft {
    id: String,
    ox: i32,
    oy: i32,
    ow: u32,
    oh: u32,
    pw: u32,
    ph: u32,
    px: i64,
    py: i64,
}

/// Place every display on one canvas that matches the desk arrangement.
pub fn layout_monitors(
    monitors: &[MonitorInput],
    limits: OutputLimits,
) -> Result<Layout, LayoutError> {
    if monitors.is_empty() {
        return Err(LayoutError::NoDisplays);
    }
    if limits.max_width < 2 || limits.max_height < 2 {
        return Err(LayoutError::EmptyDisplay);
    }

    let monitors = dedupe_same_origin(monitors);
    let mut drafts = Vec::with_capacity(monitors.len());
    for monitor in &monitors {
        if monitor.pixel_width == 0 || monitor.pixel_height == 0 {
            return Err(LayoutError::EmptyDisplay);
        }
        let sx = scale(monitor.origin_width, monitor.pixel_width);
        let sy = scale(monitor.origin_height, monitor.pixel_height);
        drafts.push(Draft {
            id: monitor.id.clone(),
            ox: monitor.origin_x,
            oy: monitor.origin_y,
            ow: monitor.origin_width.max(1),
            oh: monitor.origin_height.max(1),
            pw: monitor.pixel_width,
            ph: monitor.pixel_height,
            px: (f64::from(monitor.origin_x) * sx).round() as i64,
            py: (f64::from(monitor.origin_y) * sy).round() as i64,
        });
    }

    snap_axis(&mut drafts, Axis::Horizontal);
    snap_axis(&mut drafts, Axis::Vertical);

    let min_x = drafts.iter().map(|d| d.px).min().unwrap();
    let min_y = drafts.iter().map(|d| d.py).min().unwrap();
    let max_x = drafts.iter().map(|d| d.px + i64::from(d.pw)).max().unwrap();
    let max_y = drafts.iter().map(|d| d.py + i64::from(d.ph)).max().unwrap();

    let raw_w = u32::try_from(max_x - min_x).map_err(|_| LayoutError::EmptyDisplay)?;
    let raw_h = u32::try_from(max_y - min_y).map_err(|_| LayoutError::EmptyDisplay)?;
    if raw_w == 0 || raw_h == 0 {
        return Err(LayoutError::EmptyDisplay);
    }
    // H.264 needs even dimensions. The extra column or row stays black.
    let canvas_width = raw_w + (raw_w % 2);
    let canvas_height = raw_h + (raw_h % 2);
    let (output_width, output_height) = fit_even(canvas_width, canvas_height, limits);

    let mut placed = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let canvas_x = u32::try_from(draft.px - min_x).map_err(|_| LayoutError::EmptyDisplay)?;
        let canvas_y = u32::try_from(draft.py - min_y).map_err(|_| LayoutError::EmptyDisplay)?;
        placed.push(PlacedMonitor {
            id: draft.id,
            canvas_x,
            canvas_y,
            width: draft.pw,
            height: draft.ph,
        });
    }

    Ok(Layout {
        canvas_width,
        canvas_height,
        output_width,
        output_height,
        monitors: placed,
    })
}

/// Mirrored displays share one origin rectangle. Keep the first in a stable
/// order so the picture is recorded once.
fn dedupe_same_origin(monitors: &[MonitorInput]) -> Vec<MonitorInput> {
    let mut ordered: Vec<&MonitorInput> = monitors.iter().collect();
    ordered.sort_by(|a, b| a.id.cmp(&b.id).then(a.origin_x.cmp(&b.origin_x)));
    let mut kept = Vec::new();
    for monitor in ordered {
        let duplicate = kept.iter().any(|other: &MonitorInput| {
            other.origin_x == monitor.origin_x
                && other.origin_y == monitor.origin_y
                && other.origin_width == monitor.origin_width
                && other.origin_height == monitor.origin_height
        });
        if !duplicate {
            kept.push(monitor.clone());
        }
    }
    kept
}

fn scale(origin: u32, pixels: u32) -> f64 {
    if origin == 0 {
        1.0
    } else {
        f64::from(pixels) / f64::from(origin)
    }
}

#[derive(Clone, Copy)]
enum Axis {
    Horizontal,
    Vertical,
}

fn snap_axis(drafts: &mut [Draft], axis: Axis) {
    let mut order: Vec<usize> = (0..drafts.len()).collect();
    order.sort_by_key(|&i| match axis {
        Axis::Horizontal => (drafts[i].ox, drafts[i].oy, drafts[i].ox),
        Axis::Vertical => (drafts[i].oy, drafts[i].ox, drafts[i].oy),
    });

    let mut seen: Vec<usize> = Vec::new();
    for index in order {
        let mut best: Option<(i64, i64)> = None;
        for &other in &seen {
            let (touch, overlap, snapped) = match axis {
                Axis::Horizontal => {
                    let left_end = i64::from(drafts[other].ox) + i64::from(drafts[other].ow);
                    let touch = (i64::from(drafts[index].ox) - left_end).abs()
                        <= i64::from(ADJACENCY_TOLERANCE_PX);
                    let overlap = overlap_len(
                        drafts[other].oy,
                        drafts[other].oh,
                        drafts[index].oy,
                        drafts[index].oh,
                    );
                    let snapped = drafts[other].px + i64::from(drafts[other].pw);
                    (touch, overlap, snapped)
                }
                Axis::Vertical => {
                    let top_end = i64::from(drafts[other].oy) + i64::from(drafts[other].oh);
                    let touch = (i64::from(drafts[index].oy) - top_end).abs()
                        <= i64::from(ADJACENCY_TOLERANCE_PX);
                    let overlap = overlap_len(
                        drafts[other].ox,
                        drafts[other].ow,
                        drafts[index].ox,
                        drafts[index].ow,
                    );
                    let snapped = drafts[other].py + i64::from(drafts[other].ph);
                    (touch, overlap, snapped)
                }
            };
            if touch
                && overlap > 0
                && best
                    .map(|(best_overlap, _)| overlap > best_overlap)
                    .unwrap_or(true)
            {
                best = Some((overlap, snapped));
            }
        }
        if let Some((_, snapped)) = best {
            match axis {
                Axis::Horizontal => drafts[index].px = snapped,
                Axis::Vertical => drafts[index].py = snapped,
            }
        }
        seen.push(index);
    }
}

fn overlap_len(a: i32, a_len: u32, b: i32, b_len: u32) -> i64 {
    let a0 = i64::from(a);
    let a1 = a0 + i64::from(a_len);
    let b0 = i64::from(b);
    let b1 = b0 + i64::from(b_len);
    (a1.min(b1) - a0.max(b0)).max(0)
}

fn fit_even(src_w: u32, src_h: u32, limits: OutputLimits) -> (u32, u32) {
    let (mut w, mut h) = if src_w <= limits.max_width && src_h <= limits.max_height {
        (src_w, src_h)
    } else if u64::from(src_w) * u64::from(limits.max_height)
        >= u64::from(src_h) * u64::from(limits.max_width)
    {
        let w = limits.max_width;
        let h = ((u64::from(src_h) * u64::from(w)) / u64::from(src_w)).max(2) as u32;
        (w, h)
    } else {
        let h = limits.max_height;
        let w = ((u64::from(src_w) * u64::from(h)) / u64::from(src_h)).max(2) as u32;
        (w, h)
    };
    w = even_at_least_2(w.min(limits.max_width));
    h = even_at_least_2(h.min(limits.max_height));
    (w, h)
}

fn even_at_least_2(value: u32) -> u32 {
    let even = value - (value % 2);
    even.max(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono(id: &str, x: i32, y: i32, w: u32, h: u32) -> MonitorInput {
        MonitorInput {
            id: id.into(),
            origin_x: x,
            origin_y: y,
            origin_width: w,
            origin_height: h,
            pixel_width: w,
            pixel_height: h,
        }
    }

    fn limits() -> OutputLimits {
        OutputLimits::default()
    }

    fn by_id<'a>(layout: &'a Layout, id: &str) -> &'a PlacedMonitor {
        layout.monitors.iter().find(|m| m.id == id).unwrap()
    }

    #[test]
    fn spec_example_two_portrait_plus_one_landscape() {
        // Two vertical 2560x1440 panels (1440 wide) and one horizontal 2560x1440,
        // with the horizontal panel starting lower so the tops are not flush.
        let monitors = vec![
            mono("left", 0, 0, 1440, 2560),
            mono("middle", 1440, 0, 1440, 2560),
            mono("right", 2880, 560, 2560, 1440),
        ];
        let layout = layout_monitors(&monitors, limits()).unwrap();
        assert_eq!(layout.canvas_width, 5440);
        assert_eq!(layout.canvas_height, 2560);
        assert_eq!(by_id(&layout, "left").canvas_x, 0);
        assert_eq!(by_id(&layout, "middle").canvas_x, 1440);
        assert_eq!(by_id(&layout, "right").canvas_x, 2880);
        assert_eq!(by_id(&layout, "right").canvas_y, 560);
        assert!(layout.output_width <= crate::MAX_OUTPUT_WIDTH);
        assert!(layout.output_height <= crate::MAX_OUTPUT_HEIGHT);
        assert_eq!(layout.output_width % 2, 0);
        assert_eq!(layout.output_height % 2, 0);
        // The desk fits inside the encoder cap, so the file keeps the canvas.
        assert_eq!(layout.output_width, 5440);
        assert_eq!(layout.output_height, 2560);
    }

    #[test]
    fn negative_origin_puts_the_left_monitor_first() {
        let monitors = vec![
            mono("left", -1920, 0, 1920, 1080),
            mono("primary", 0, 0, 1920, 1080),
        ];
        let layout = layout_monitors(&monitors, limits()).unwrap();
        assert_eq!(layout.canvas_width, 3840);
        assert_eq!(layout.canvas_height, 1080);
        assert_eq!(by_id(&layout, "left").canvas_x, 0);
        assert_eq!(by_id(&layout, "primary").canvas_x, 1920);
        assert_eq!((layout.output_width, layout.output_height), (3840, 1080));
    }

    #[test]
    fn gap_between_monitors_is_kept() {
        let monitors = vec![mono("a", 0, 0, 100, 80), mono("b", 200, 0, 100, 80)];
        let layout = layout_monitors(&monitors, limits()).unwrap();
        assert_eq!(layout.canvas_width, 300);
        assert_eq!(by_id(&layout, "b").canvas_x, 200);
    }

    #[test]
    fn retina_pair_meets_at_the_pixel_edge() {
        let monitors = vec![
            MonitorInput {
                id: "a".into(),
                origin_x: 0,
                origin_y: 0,
                origin_width: 1440,
                origin_height: 900,
                pixel_width: 2880,
                pixel_height: 1800,
            },
            MonitorInput {
                id: "b".into(),
                origin_x: 1440,
                origin_y: 0,
                origin_width: 1440,
                origin_height: 900,
                pixel_width: 2880,
                pixel_height: 1800,
            },
        ];
        let layout = layout_monitors(&monitors, limits()).unwrap();
        assert_eq!(layout.canvas_width, 5760);
        assert_eq!(layout.canvas_height, 1800);
        assert_eq!(by_id(&layout, "b").canvas_x, 2880);
    }

    #[test]
    fn mixed_dpi_neighbors_are_snapped_together() {
        let monitors = vec![
            MonitorInput {
                id: "retina".into(),
                origin_x: 0,
                origin_y: 0,
                origin_width: 1440,
                origin_height: 900,
                pixel_width: 2880,
                pixel_height: 1800,
            },
            MonitorInput {
                id: "hd".into(),
                origin_x: 1440,
                origin_y: 0,
                origin_width: 1920,
                origin_height: 1080,
                pixel_width: 1920,
                pixel_height: 1080,
            },
        ];
        let layout = layout_monitors(&monitors, limits()).unwrap();
        assert_eq!(by_id(&layout, "hd").canvas_x, 2880);
        assert_eq!(by_id(&layout, "hd").canvas_y, 0);
        assert_eq!(layout.canvas_width, 2880 + 1920);
        assert_eq!(layout.canvas_height, 1800);
    }

    #[test]
    fn stacked_mixed_dpi_monitors_snap_vertically() {
        let monitors = vec![
            MonitorInput {
                id: "top".into(),
                origin_x: 0,
                origin_y: 0,
                origin_width: 100,
                origin_height: 100,
                pixel_width: 200,
                pixel_height: 200,
            },
            MonitorInput {
                id: "bottom".into(),
                origin_x: 0,
                origin_y: 100,
                origin_width: 100,
                origin_height: 100,
                pixel_width: 100,
                pixel_height: 100,
            },
        ];
        let layout = layout_monitors(&monitors, limits()).unwrap();
        assert_eq!(by_id(&layout, "bottom").canvas_y, 200);
        assert_eq!(layout.canvas_width, 200);
        assert_eq!(layout.canvas_height, 300);
    }

    #[test]
    fn odd_canvas_grows_by_one_black_pixel() {
        let layout = layout_monitors(&[mono("only", 0, 0, 101, 40)], limits()).unwrap();
        assert_eq!(layout.canvas_width, 102);
        assert_eq!(layout.canvas_height, 40);
        assert_eq!(by_id(&layout, "only").width, 101);
    }

    #[test]
    fn small_desktop_is_not_upscaled() {
        let layout = layout_monitors(&[mono("only", 0, 0, 100, 80)], limits()).unwrap();
        assert_eq!((layout.output_width, layout.output_height), (100, 80));
    }

    #[test]
    fn wide_desktop_under_the_cap_is_kept() {
        let layout = layout_monitors(&[mono("wide", 0, 0, 8000, 2000)], limits()).unwrap();
        assert_eq!((layout.output_width, layout.output_height), (8000, 2000));
    }

    #[test]
    fn tall_desktop_under_the_cap_is_kept() {
        let layout = layout_monitors(&[mono("tall", 0, 0, 1000, 8000)], limits()).unwrap();
        assert_eq!((layout.output_width, layout.output_height), (1000, 8000));
    }

    #[test]
    fn canvas_past_the_encoder_cap_keeps_its_aspect() {
        let layout = layout_monitors(&[mono("huge", 0, 0, 20_000, 4_000)], limits()).unwrap();
        assert_eq!(layout.canvas_width, 20_000);
        assert_eq!(layout.canvas_height, 4_000);
        assert_eq!(layout.output_width, 8192);
        assert_eq!(layout.output_height, 1638);
        assert_eq!(layout.output_width % 2, 0);
        assert_eq!(layout.output_height % 2, 0);
        assert!(layout.output_width <= 8192);
        assert!(layout.output_height <= 8192);
    }

    #[test]
    fn empty_and_zero_size_are_errors() {
        assert_eq!(
            layout_monitors(&[], limits()).unwrap_err(),
            LayoutError::NoDisplays
        );
        let zero = MonitorInput {
            id: "z".into(),
            origin_x: 0,
            origin_y: 0,
            origin_width: 100,
            origin_height: 100,
            pixel_width: 0,
            pixel_height: 100,
        };
        assert_eq!(
            layout_monitors(&[zero], limits()).unwrap_err(),
            LayoutError::EmptyDisplay
        );
    }
}
