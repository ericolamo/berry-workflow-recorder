//! Decide when a running session must open a new segment because the desk changed.
//!
//! Identity is the monitor name plus its arrangement, not the OS handle. A replug
//! often mints a new handle for the same panel. That alone is not a new layout.
//! Unplugging or moving a panel is.

use crate::{layout_monitors, scaled_output, Layout, MonitorInput, OutputLimits, Resolution};

/// Black square written while nothing is attached, so the session stays open.
pub const PLACEHOLDER_EDGE: u32 = 16;

/// More than this many failed or fully black frames means the capture handles
/// are probably stale and should be opened again.
pub const BLACK_FRAME_LIMIT: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayDesc {
    pub name: String,
    pub handle: String,
    pub origin_x: i32,
    pub origin_y: i32,
    pub origin_width: u32,
    pub origin_height: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

impl DisplayDesc {
    /// Name, arrangement, and captured pixel size. Handle ids are not part of
    /// this, so a replug of the same panel is not a new layout. A rotation or
    /// resolution change is, because the pixel size changes.
    fn arrangement(&self) -> (&str, i32, i32, u32, u32, u32, u32) {
        (
            self.name.trim(),
            self.origin_x,
            self.origin_y,
            self.origin_width,
            self.origin_height,
            self.pixel_width,
            self.pixel_height,
        )
    }
}

/// True when the desks differ by name or geometry. Handle ids are ignored.
pub fn displays_changed(before: &[DisplayDesc], after: &[DisplayDesc]) -> bool {
    let mut left: Vec<_> = before.iter().map(DisplayDesc::arrangement).collect();
    let mut right: Vec<_> = after.iter().map(DisplayDesc::arrangement).collect();
    left.sort();
    right.sort();
    left != right
}

pub fn handles_changed(before: &[DisplayDesc], after: &[DisplayDesc]) -> bool {
    let mut left: Vec<&str> = before.iter().map(|d| d.handle.as_str()).collect();
    let mut right: Vec<&str> = after.iter().map(|d| d.handle.as_str()).collect();
    left.sort_unstable();
    right.sort_unstable();
    left != right
}

pub fn black_frames_force_refresh(consecutive: u32) -> bool {
    consecutive > BLACK_FRAME_LIMIT
}

/// A fresh enumeration is worth applying when the desk changed, or when captures
/// have been black long enough and the OS has handed out different handles.
pub fn refresh_needed(current: &[DisplayDesc], observed: &[DisplayDesc], black_streak: u32) -> bool {
    displays_changed(current, observed)
        || (black_frames_force_refresh(black_streak) && handles_changed(current, observed))
}

pub fn stable_id(desc: &DisplayDesc, group: &[DisplayDesc]) -> String {
    let name = desc.name.trim();
    if !name.is_empty() {
        let copies = group
            .iter()
            .filter(|other| other.name.trim() == name)
            .count();
        if copies <= 1 {
            return name.to_string();
        }
    }
    let device = desc.handle.trim();
    if !device.is_empty() {
        return device.to_string();
    }
    name.to_string()
}

pub fn is_excluded(desc: &DisplayDesc, group: &[DisplayDesc], excluded: &[String]) -> bool {
    let id = stable_id(desc, group);
    excluded
        .iter()
        .any(|item| item == &id || item == &desc.name || item == &desc.handle)
}

/// Drop a mirrored copy that occupies the same origin rectangle.
pub fn dedupe_mirrors(descs: &[DisplayDesc]) -> Vec<DisplayDesc> {
    let mut ordered: Vec<&DisplayDesc> = descs.iter().collect();
    ordered.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(a.handle.cmp(&b.handle))
            .then(a.origin_x.cmp(&b.origin_x))
            .then(a.origin_y.cmp(&b.origin_y))
    });
    let mut kept = Vec::new();
    for desc in ordered {
        let duplicate = kept.iter().any(|other: &DisplayDesc| same_origin(other, desc));
        if !duplicate {
            kept.push(desc.clone());
        }
    }
    kept
}

fn same_origin(a: &DisplayDesc, b: &DisplayDesc) -> bool {
    a.origin_x == b.origin_x
        && a.origin_y == b.origin_y
        && a.origin_width == b.origin_width
        && a.origin_height == b.origin_height
}

pub fn included_inputs(descs: &[DisplayDesc], excluded: &[String]) -> Vec<MonitorInput> {
    let unique = dedupe_mirrors(descs);
    unique
        .iter()
        .filter(|desc| !is_excluded(desc, &unique, excluded))
        .map(|desc| MonitorInput {
            id: stable_id(desc, &unique),
            origin_x: desc.origin_x,
            origin_y: desc.origin_y,
            origin_width: desc.origin_width.max(1),
            origin_height: desc.origin_height.max(1),
            pixel_width: desc.pixel_width.max(1),
            pixel_height: desc.pixel_height.max(1),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimSegment {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub placeholder: bool,
}

#[derive(Debug, Clone)]
pub enum SimStep {
    Topology(Vec<DisplayDesc>),
    Frame { all_black: bool },
}

/// Replay a scripted desk the way the recorder rotates segments.
/// A topology that matches by name and geometry, even with new handles, stays
/// on the same segment. Zero displays keep the session on a placeholder.
pub fn simulate_hotplug(
    steps: &[SimStep],
    excluded: &[String],
    resolution: Resolution,
) -> Vec<SimSegment> {
    let limits = OutputLimits {
        max_width: 16_384,
        max_height: 16_384,
    };
    let mut current: Vec<DisplayDesc> = Vec::new();
    let mut open: Option<SimSegment> = None;
    let mut done = Vec::new();
    let mut black = 0u32;
    let mut started = false;

    for step in steps {
        match step {
            SimStep::Topology(next) => {
                if started && !refresh_needed(&current, next, black) {
                    current = next.clone();
                    continue;
                }
                started = true;
                black = 0;
                close_open(&mut open, &mut done);
                current = next.clone();
                open = Some(segment_for(&current, excluded, resolution, limits));
            }
            SimStep::Frame { all_black } => {
                let Some(segment) = open.as_mut() else {
                    continue;
                };
                segment.frames += 1;
                if *all_black && !segment.placeholder {
                    black += 1;
                } else {
                    black = 0;
                }
            }
        }
    }
    close_open(&mut open, &mut done);
    done
}

fn close_open(open: &mut Option<SimSegment>, done: &mut Vec<SimSegment>) {
    if let Some(segment) = open.take() {
        if segment.frames > 0 {
            done.push(segment);
        }
    }
}

fn segment_for(
    descs: &[DisplayDesc],
    excluded: &[String],
    resolution: Resolution,
    limits: OutputLimits,
) -> SimSegment {
    let inputs = included_inputs(descs, excluded);
    if inputs.is_empty() {
        return SimSegment {
            width: PLACEHOLDER_EDGE,
            height: PLACEHOLDER_EDGE,
            frames: 0,
            placeholder: true,
        };
    }
    let layout = layout_for(&inputs, resolution, limits);
    SimSegment {
        width: layout.output_width,
        height: layout.output_height,
        frames: 0,
        placeholder: false,
    }
}

pub fn layout_for(inputs: &[MonitorInput], resolution: Resolution, limits: OutputLimits) -> Layout {
    let mut layout = layout_monitors(inputs, limits).unwrap_or(Layout {
        canvas_width: PLACEHOLDER_EDGE,
        canvas_height: PLACEHOLDER_EDGE,
        output_width: PLACEHOLDER_EDGE,
        output_height: PLACEHOLDER_EDGE,
        monitors: Vec::new(),
    });
    let (width, height) = scaled_output(layout.canvas_width, layout.canvas_height, resolution);
    layout.output_width = width;
    layout.output_height = height;
    layout
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinPlan {
    Copy,
    Pad { width: u32, height: u32 },
}

/// Largest even canvas. Copy only when every segment already has that size.
pub fn join_plan(sizes: &[(u32, u32)]) -> JoinPlan {
    if sizes.is_empty() {
        return JoinPlan::Copy;
    }
    let width = even_up(sizes.iter().map(|size| size.0).max().unwrap_or(2));
    let height = even_up(sizes.iter().map(|size| size.1).max().unwrap_or(2));
    let uniform = sizes.iter().all(|size| size.0 == width && size.1 == height);
    if uniform {
        JoinPlan::Copy
    } else {
        JoinPlan::Pad { width, height }
    }
}

fn even_up(value: u32) -> u32 {
    let value = value.max(2);
    if value % 2 == 0 {
        value
    } else {
        value + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(name: &str, handle: &str, x: i32, y: i32, w: u32, h: u32) -> DisplayDesc {
        DisplayDesc {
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

    fn eric_desk(handles: [&str; 3]) -> Vec<DisplayDesc> {
        vec![
            panel("Left", handles[0], 0, 0, 1440, 2560),
            panel("Center", handles[1], 1440, 560, 2560, 1440),
            panel("Right", handles[2], 4000, 0, 1440, 2560),
        ]
    }

    fn tiny_desk(handles: [&str; 3]) -> Vec<DisplayDesc> {
        vec![
            panel("Left", handles[0], 0, 0, 32, 64),
            panel("Center", handles[1], 32, 16, 64, 32),
            panel("Right", handles[2], 96, 0, 32, 64),
        ]
    }

    #[test]
    fn three_to_one_to_three_ignores_new_handle_ids() {
        let first = eric_desk(["h1", "h2", "h3"]);
        let laptop = vec![panel("Center", "h9", 1440, 560, 2560, 1440)];
        let again = eric_desk(["n1", "n2", "n3"]);
        assert!(displays_changed(&first, &laptop));
        assert!(displays_changed(&laptop, &again));
        assert!(!displays_changed(&first, &again));
        assert!(handles_changed(&first, &again));
        assert!(!refresh_needed(&first, &again, 0));
        assert!(refresh_needed(&first, &again, 4));
        assert!(!black_frames_force_refresh(3));
        assert!(black_frames_force_refresh(4));
    }

    #[test]
    fn scripted_unplug_and_replug_rotates_three_segments() {
        let steps = vec![
            SimStep::Topology(tiny_desk(["a", "b", "c"])),
            SimStep::Frame { all_black: false },
            SimStep::Topology(vec![panel("Center", "b2", 32, 16, 64, 32)]),
            SimStep::Frame { all_black: false },
            SimStep::Frame { all_black: false },
            SimStep::Topology(tiny_desk(["x", "y", "z"])),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 3, "{segments:?}");
        assert!(!segments[0].placeholder && !segments[2].placeholder);
        assert!(!segments[1].placeholder);
        assert_eq!(segments[0].frames, 1);
        assert_eq!(segments[1].frames, 2);
        assert_eq!(segments[2].frames, 1);
        assert_eq!(segments[0].width, segments[2].width);
        assert_eq!(segments[0].height, segments[2].height);
        assert!(segments[1].width < segments[0].width);
        assert_eq!(
            join_plan(&[
                (segments[0].width, segments[0].height),
                (segments[1].width, segments[1].height),
                (segments[2].width, segments[2].height),
            ]),
            JoinPlan::Pad {
                width: segments[0].width,
                height: segments[0].height,
            }
        );
    }

    #[test]
    fn same_desk_with_new_handles_does_not_cut_a_segment() {
        let steps = vec![
            SimStep::Topology(tiny_desk(["a", "b", "c"])),
            SimStep::Frame { all_black: false },
            SimStep::Topology(tiny_desk(["x", "y", "z"])),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].frames, 2);
    }

    #[test]
    fn zero_displays_keep_a_placeholder_until_the_desk_returns() {
        let steps = vec![
            SimStep::Topology(tiny_desk(["a", "b", "c"])),
            SimStep::Frame { all_black: false },
            SimStep::Topology(Vec::new()),
            SimStep::Frame { all_black: true },
            SimStep::Topology(tiny_desk(["x", "y", "z"])),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 3);
        assert!(segments[1].placeholder);
        assert_eq!(
            (segments[1].width, segments[1].height),
            (PLACEHOLDER_EDGE, PLACEHOLDER_EDGE)
        );
        assert_eq!(segments[0].width, segments[2].width);
    }

    #[test]
    fn exclusions_follow_the_name_across_new_handles() {
        let desk = tiny_desk(["a", "b", "c"]);
        let inputs = included_inputs(&desk, &["Right".into()]);
        assert_eq!(inputs.len(), 2);
        assert!(inputs.iter().all(|monitor| monitor.id != "Right"));
        let again = tiny_desk(["x", "y", "z"]);
        let inputs = included_inputs(&again, &["Right".into()]);
        assert_eq!(inputs.len(), 2);
    }

    #[test]
    fn rotation_and_resolution_and_primary_each_start_a_segment() {
        let landscape = vec![panel("Center", "h1", 0, 0, 2560, 1440)];
        let portrait = vec![panel("Center", "h1", 0, 0, 1440, 2560)];
        assert!(displays_changed(&landscape, &portrait));
        let steps = vec![
            SimStep::Topology(landscape),
            SimStep::Frame { all_black: false },
            SimStep::Topology(portrait),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 2);
        assert_ne!(
            (segments[0].width, segments[0].height),
            (segments[1].width, segments[1].height)
        );

        let hd = vec![panel("Center", "h1", 0, 0, 1920, 1080)];
        let mut sharper = panel("Center", "h1", 0, 0, 1920, 1080);
        sharper.pixel_width = 3840;
        sharper.pixel_height = 2160;
        assert!(displays_changed(&hd, &[sharper.clone()]));
        let steps = vec![
            SimStep::Topology(hd),
            SimStep::Frame { all_black: false },
            SimStep::Topology(vec![sharper]),
            SimStep::Frame { all_black: false },
        ];
        assert_eq!(simulate_hotplug(&steps, &[], Resolution::Native).len(), 2);

        let primary_a = vec![
            panel("Laptop", "a", 0, 0, 1920, 1080),
            panel("External", "b", 1920, 0, 2560, 1440),
        ];
        let primary_b = vec![
            panel("External", "b2", 0, 0, 2560, 1440),
            panel("Laptop", "a2", -1920, 200, 1920, 1080),
        ];
        let steps = vec![
            SimStep::Topology(primary_a),
            SimStep::Frame { all_black: false },
            SimStep::Topology(primary_b),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 2);
    }

    #[test]
    fn laptop_screen_off_and_on_and_an_exclusion_survives_reconnect() {
        let docked = vec![
            panel("Laptop", "L1", 0, 0, 1920, 1200),
            panel("External", "E1", 1920, 0, 2560, 1440),
        ];
        let lid_closed = vec![panel("External", "E2", 0, 0, 2560, 1440)];
        let reopened = vec![
            panel("Laptop", "L9", 0, 0, 1920, 1200),
            panel("External", "E9", 1920, 0, 2560, 1440),
        ];
        let steps = vec![
            SimStep::Topology(docked.clone()),
            SimStep::Frame { all_black: false },
            SimStep::Topology(lid_closed),
            SimStep::Frame { all_black: false },
            SimStep::Topology(reopened.clone()),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 3);
        assert!(segments[1].width < segments[0].width);
        assert_eq!(segments[0].width, segments[2].width);

        let steps = vec![
            SimStep::Topology(docked),
            SimStep::Frame { all_black: false },
            SimStep::Topology(reopened),
            SimStep::Frame { all_black: false },
        ];
        let kept = simulate_hotplug(&steps, &["Laptop".into()], Resolution::Native);
        assert_eq!(kept.len(), 1, "same external geometry stays one segment");
        assert!(kept[0].width < segments[0].width);
    }

    #[test]
    fn a_mirrored_pair_is_one_screen() {
        let mirror = vec![
            panel("Primary", "a", 0, 0, 1920, 1080),
            panel("Clone", "b", 0, 0, 1920, 1080),
        ];
        let inputs = included_inputs(&mirror, &[]);
        assert_eq!(inputs.len(), 1);
        let steps = vec![
            SimStep::Topology(mirror),
            SimStep::Frame { all_black: false },
        ];
        let segments = simulate_hotplug(&steps, &[], Resolution::Native);
        assert_eq!(segments.len(), 1);
        assert_eq!((segments[0].width, segments[0].height), (1920, 1080));
    }

    #[test]
    fn uniform_segments_copy_and_mixed_segments_pad() {
        assert_eq!(join_plan(&[(64, 32), (64, 32)]), JoinPlan::Copy);
        assert_eq!(
            join_plan(&[(64, 32), (32, 16)]),
            JoinPlan::Pad {
                width: 64,
                height: 32
            }
        );
    }
}
