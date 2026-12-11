//! One test for each common desk. Coordinates are synthetic. The compositor
//! does not need a real monitor.

use recorder_core::{layout_monitors, render_frame, FramePixels, MonitorInput, OutputLimits};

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

fn scaled(
    id: &str,
    x: i32,
    y: i32,
    origin_w: u32,
    origin_h: u32,
    pixel_w: u32,
    pixel_h: u32,
) -> MonitorInput {
    MonitorInput {
        id: id.into(),
        origin_x: x,
        origin_y: y,
        origin_width: origin_w,
        origin_height: origin_h,
        pixel_width: pixel_w,
        pixel_height: pixel_h,
    }
}

fn limits() -> OutputLimits {
    OutputLimits::default()
}

fn placed<'a>(
    layout: &'a recorder_core::Layout,
    id: &str,
) -> &'a recorder_core::PlacedMonitor {
    layout.monitors.iter().find(|monitor| monitor.id == id).unwrap()
}

fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for pixel in buf.as_chunks_mut::<4>().0 {
        *pixel = rgba;
    }
    buf
}

fn pixel(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [buf[index], buf[index + 1], buf[index + 2], buf[index + 3]]
}

#[test]
fn single_monitor_is_just_that_screen() {
    for (name, w, h) in [("laptop", 1920, 1200), ("external", 2560, 1440)] {
        let layout = layout_monitors(&[mono(name, 0, 0, w, h)], limits()).unwrap();
        assert_eq!(layout.monitors.len(), 1);
        assert_eq!((layout.canvas_width, layout.canvas_height), (w, h));
        assert_eq!((layout.output_width, layout.output_height), (w, h));
        assert_eq!(placed(&layout, name).canvas_x, 0);
        assert_eq!(placed(&layout, name).canvas_y, 0);
    }
}

#[test]
fn dual_monitors_side_by_side_stacked_and_offset() {
    let side = layout_monitors(
        &[
            mono("left", 0, 0, 1920, 1080),
            mono("right", 1920, 0, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&side, "right").canvas_x, 1920);
    assert_eq!(side.canvas_width, 3840);
    assert_eq!(side.canvas_height, 1080);

    let stacked = layout_monitors(
        &[
            mono("top", 0, 0, 1920, 1080),
            mono("bottom", 0, 1080, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&stacked, "bottom").canvas_y, 1080);
    assert_eq!(stacked.canvas_height, 2160);
    assert_eq!(stacked.canvas_width, 1920);

    let offset = layout_monitors(
        &[
            mono("left", 0, 0, 400, 300),
            mono("right", 400, 120, 400, 300),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&offset, "right").canvas_x, 400);
    assert_eq!(placed(&offset, "right").canvas_y, 120);
    assert_eq!(offset.canvas_width, 800);
    assert_eq!(offset.canvas_height, 420);

    let misaligned = layout_monitors(
        &[
            mono("top", 0, 0, 800, 400),
            mono("bottom", 50, 400, 800, 400),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&misaligned, "bottom").canvas_x, 50);
    assert_eq!(placed(&misaligned, "bottom").canvas_y, 400);
}

#[test]
fn a_one_pixel_rounding_gap_closes_and_a_real_gap_stays() {
    let snapped = layout_monitors(
        &[
            mono("a", 0, 0, 100, 80),
            mono("b", 101, 0, 100, 80),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&snapped, "b").canvas_x, 100);
    assert_eq!(snapped.canvas_width, 200);

    let gap = layout_monitors(
        &[mono("a", 0, 0, 100, 80), mono("b", 140, 0, 100, 80)],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&gap, "b").canvas_x, 140);
    assert_eq!(gap.canvas_width, 240);
}

#[test]
fn three_monitors_include_two_portrait_and_one_landscape() {
    let monitors = vec![
        mono("left", 0, 0, 1440, 2560),
        mono("center", 1440, 560, 2560, 1440),
        mono("right", 4000, 0, 1440, 2560),
    ];
    let layout = layout_monitors(&monitors, limits()).unwrap();
    assert_eq!(layout.monitors.len(), 3);
    assert_eq!(placed(&layout, "left").width, 1440);
    assert_eq!(placed(&layout, "left").height, 2560);
    assert_eq!(placed(&layout, "center").width, 2560);
    assert_eq!(placed(&layout, "center").height, 1440);
    assert_eq!(placed(&layout, "center").canvas_x, 1440);
    assert_eq!(placed(&layout, "center").canvas_y, 560);
    assert_eq!(placed(&layout, "right").canvas_x, 4000);
    assert_eq!(layout.canvas_width, 5440);
    assert_eq!(layout.canvas_height, 2560);
    assert!(layout.output_width <= 8192);
    assert!(layout.output_height <= 8192);
    assert_eq!(layout.output_width % 2, 0);

    let four = layout_monitors(
        &[
            mono("a", 0, 0, 800, 600),
            mono("b", 800, 0, 800, 600),
            mono("c", 1600, 0, 800, 600),
            mono("d", 2400, 0, 800, 600),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(four.monitors.len(), 4);
    assert_eq!(four.canvas_width, 3200);
}

#[test]
fn portrait_and_landscape_keep_their_own_pixel_size() {
    let layout = layout_monitors(
        &[
            mono("portrait", 0, 0, 1080, 1920),
            mono("landscape", 1080, 0, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(
        (placed(&layout, "portrait").width, placed(&layout, "portrait").height),
        (1080, 1920)
    );
    assert_eq!(
        (
            placed(&layout, "landscape").width,
            placed(&layout, "landscape").height
        ),
        (1920, 1080)
    );
    assert_eq!(layout.canvas_height, 1920);
}

#[test]
fn negative_coordinates_shift_onto_the_canvas() {
    let layout = layout_monitors(
        &[
            mono("left", -1920, -200, 1920, 1080),
            mono("primary", 0, 0, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&layout, "left").canvas_x, 0);
    assert_eq!(placed(&layout, "left").canvas_y, 0);
    assert_eq!(placed(&layout, "primary").canvas_x, 1920);
    assert_eq!(placed(&layout, "primary").canvas_y, 200);
    assert_eq!(layout.canvas_width, 3840);
    assert_eq!(layout.canvas_height, 1280);

    let above = layout_monitors(
        &[
            mono("above", 0, -1080, 1920, 1080),
            mono("primary", 0, 0, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&above, "above").canvas_y, 0);
    assert_eq!(placed(&above, "primary").canvas_y, 1080);
}

#[test]
fn mixed_dpi_edges_meet_for_125_150_and_200_percent() {
    // 125%: logical 1536x864 is 1920x1080 physical, beside a 100% 1920x1080.
    let dpi_125 = layout_monitors(
        &[
            scaled("laptop", 0, 0, 1536, 864, 1920, 1080),
            scaled("external", 1536, 0, 1920, 1080, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&dpi_125, "external").canvas_x, 1920);
    assert_eq!(dpi_125.canvas_width, 3840);

    // 150%: logical 1280x720 is 1920x1080 physical.
    let dpi_150 = layout_monitors(
        &[
            scaled("laptop", 0, 0, 1280, 720, 1920, 1080),
            scaled("external", 1280, 0, 1920, 1080, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(placed(&dpi_150, "external").canvas_x, 1920);
    assert_eq!(dpi_150.canvas_width, 3840);

    // 200% Retina points beside a 1x panel.
    let retina = layout_monitors(
        &[
            scaled("retina", 0, 0, 1440, 900, 2880, 1800),
            scaled("hd", 1440, 0, 1920, 1080, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    let join = placed(&retina, "hd").canvas_x;
    assert_eq!(join, 2880);
    assert_eq!(retina.canvas_width, 2880 + 1920);

    let red = solid(2880, 1800, [220, 10, 10, 255]);
    let blue = solid(1920, 1080, [10, 10, 220, 255]);
    let frame = render_frame(
        &retina,
        &[
            FramePixels {
                id: "retina",
                width: 2880,
                height: 1800,
                rgba: &red,
            },
            FramePixels {
                id: "hd",
                width: 1920,
                height: 1080,
                rgba: &blue,
            },
        ],
    )
    .unwrap();
    assert_eq!(pixel(&frame, retina.canvas_width, join - 1, 10)[0], 220);
    assert_eq!(pixel(&frame, retina.canvas_width, join, 10)[2], 220);
    assert_eq!(pixel(&frame, retina.canvas_width, join - 1, 10)[2], 10);
}

#[test]
fn mirrored_displays_are_recorded_once() {
    let layout = layout_monitors(
        &[
            mono("primary", 0, 0, 1920, 1080),
            mono("clone", 0, 0, 1920, 1080),
        ],
        limits(),
    )
    .unwrap();
    assert_eq!(layout.monitors.len(), 1);
    assert_eq!((layout.canvas_width, layout.canvas_height), (1920, 1080));
}

#[test]
fn encoder_cap_scales_a_very_wide_canvas_without_cropping_the_aspect() {
    let layout = layout_monitors(&[mono("wall", 0, 0, 20_000, 4_000)], limits()).unwrap();
    assert_eq!(layout.canvas_width, 20_000);
    assert_eq!(layout.output_width, 8192);
    assert_eq!(layout.output_height, 1638);
    assert!(layout.output_width <= 8192);
    assert!(layout.output_height <= 8192);
}
