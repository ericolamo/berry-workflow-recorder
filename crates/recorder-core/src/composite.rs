//! Draw every display onto one black canvas.
//!
//! The canvas matches [`crate::Layout`]: arrangement, including portrait and
//! landscape together, with black everywhere a display does not cover.

use crate::Layout;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CompositeError {
    #[error("the canvas is too large to allocate")]
    TooLarge,
}

pub struct FramePixels<'a> {
    pub id: &'a str,
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA, `width * height * 4` bytes. Alpha is forced opaque.
    pub rgba: &'a [u8],
}

pub fn render_frame(
    layout: &Layout,
    frames: &[FramePixels<'_>],
) -> Result<Vec<u8>, CompositeError> {
    let (width_u, height_u) = output_size(layout);
    let width = width_u as usize;
    let height = height_u as usize;
    let bytes = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(CompositeError::TooLarge)?;
    let mut canvas = vec![0u8; bytes];
    // Opaque black, so the encoder does not treat empty areas as transparent.
    for pixel in canvas.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }

    let src_w = layout.canvas_width.max(1);
    let src_h = layout.canvas_height.max(1);
    for placed in &layout.monitors {
        let Some(frame) = frames.iter().find(|frame| frame.id == placed.id) else {
            continue;
        };
        let x = scale_axis(placed.canvas_x, src_w, width_u);
        let y = scale_axis(placed.canvas_y, src_h, height_u);
        let w = scale_axis(placed.width, src_w, width_u).max(1);
        let h = scale_axis(placed.height, src_h, height_u).max(1);
        blit(
            &mut canvas,
            Slot {
                canvas_w: width_u,
                canvas_h: height_u,
                x,
                y,
                w,
                h,
            },
            frame,
        );
    }
    Ok(canvas)
}

fn output_size(layout: &Layout) -> (u32, u32) {
    if layout.output_width >= 2 && layout.output_height >= 2 {
        (layout.output_width, layout.output_height)
    } else {
        (layout.canvas_width.max(2), layout.canvas_height.max(2))
    }
}

fn scale_axis(value: u32, src: u32, dst: u32) -> u32 {
    if src == 0 || src == dst {
        return value;
    }
    ((u64::from(value) * u64::from(dst)) / u64::from(src)) as u32
}

struct Slot {
    canvas_w: u32,
    canvas_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn blit(canvas: &mut [u8], slot: Slot, frame: &FramePixels<'_>) {
    if slot.w == 0 || slot.h == 0 || frame.width == 0 || frame.height == 0 {
        return;
    }
    let needed = (frame.width as usize)
        .saturating_mul(frame.height as usize)
        .saturating_mul(4);
    if frame.rgba.len() < needed {
        return;
    }
    if frame.width == slot.w && frame.height == slot.h {
        blit_same(canvas, slot, frame);
    } else {
        blit_nearest(canvas, slot, frame);
    }
}

fn blit_same(canvas: &mut [u8], slot: Slot, frame: &FramePixels<'_>) {
    if slot.x.saturating_add(slot.w) > slot.canvas_w
        || slot.y.saturating_add(slot.h) > slot.canvas_h
    {
        blit_nearest(canvas, slot, frame);
        return;
    }
    let row_bytes = slot.w as usize * 4;
    for row in 0..slot.h as usize {
        let src = row * frame.width as usize * 4;
        let dst = ((slot.y as usize + row) * slot.canvas_w as usize + slot.x as usize) * 4;
        canvas[dst..dst + row_bytes].copy_from_slice(&frame.rgba[src..src + row_bytes]);
        for pixel in canvas[dst..dst + row_bytes].as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
}

fn blit_nearest(canvas: &mut [u8], slot: Slot, frame: &FramePixels<'_>) {
    let Slot {
        canvas_w,
        canvas_h,
        x: dest_x,
        y: dest_y,
        w: dest_w,
        h: dest_h,
    } = slot;
    for dy in 0..dest_h {
        let y = dest_y.saturating_add(dy);
        if y >= canvas_h {
            break;
        }
        let sy = (u64::from(dy) * u64::from(frame.height) / u64::from(dest_h)) as u32;
        for dx in 0..dest_w {
            let x = dest_x.saturating_add(dx);
            if x >= canvas_w {
                break;
            }
            let sx = (u64::from(dx) * u64::from(frame.width) / u64::from(dest_w)) as u32;
            let src_i = ((sy as usize * frame.width as usize) + sx as usize) * 4;
            let dst_i = ((y as usize * canvas_w as usize) + x as usize) * 4;
            canvas[dst_i] = frame.rgba[src_i];
            canvas[dst_i + 1] = frame.rgba[src_i + 1];
            canvas[dst_i + 2] = frame.rgba[src_i + 2];
            canvas[dst_i + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout_monitors, MonitorInput, OutputLimits};

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut buf = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            buf.extend_from_slice(&rgba);
        }
        buf
    }

    fn pixel(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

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

    #[test]
    fn spec_arrangement_colors_and_black_gap() {
        let monitors = vec![
            mono("left", 0, 0, 8, 16),
            mono("middle", 8, 0, 8, 16),
            mono("right", 16, 4, 10, 6),
        ];
        let layout = layout_monitors(&monitors, OutputLimits::default()).unwrap();
        let red = solid(8, 16, [220, 10, 10, 255]);
        let green = solid(8, 16, [10, 200, 10, 255]);
        let blue = solid(10, 6, [10, 10, 220, 255]);
        let frame = render_frame(
            &layout,
            &[
                FramePixels {
                    id: "left",
                    width: 8,
                    height: 16,
                    rgba: &red,
                },
                FramePixels {
                    id: "middle",
                    width: 8,
                    height: 16,
                    rgba: &green,
                },
                FramePixels {
                    id: "right",
                    width: 10,
                    height: 6,
                    rgba: &blue,
                },
            ],
        )
        .unwrap();

        assert_eq!(pixel(&frame, layout.canvas_width, 1, 1)[0], 220);
        assert_eq!(pixel(&frame, layout.canvas_width, 9, 1)[1], 200);
        assert_eq!(pixel(&frame, layout.canvas_width, 18, 5)[2], 220);
        // Below the landscape panel, the bounding box is black.
        let below = pixel(&frame, layout.canvas_width, 18, 14);
        assert_eq!(below, [0, 0, 0, 255]);
        // The odd-pad column on the right of a 26px-wide canvas is black.
        assert_eq!(layout.canvas_width, 26);
        assert_eq!(pixel(&frame, layout.canvas_width, 25, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn missing_display_stays_black_and_bad_buffer_is_skipped() {
        let layout = layout_monitors(&[mono("only", 0, 0, 4, 4)], OutputLimits::default()).unwrap();
        let short = vec![1u8, 2, 3, 4];
        let frame = render_frame(
            &layout,
            &[FramePixels {
                id: "only",
                width: 4,
                height: 4,
                rgba: &short,
            }],
        )
        .unwrap();
        assert_eq!(pixel(&frame, 4, 0, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn mismatched_capture_is_scaled_into_the_slot() {
        let layout = layout_monitors(&[mono("only", 0, 0, 4, 2)], OutputLimits::default()).unwrap();
        let src = solid(2, 1, [9, 8, 7, 0]);
        let frame = render_frame(
            &layout,
            &[FramePixels {
                id: "only",
                width: 2,
                height: 1,
                rgba: &src,
            }],
        )
        .unwrap();
        assert_eq!(pixel(&frame, 4, 0, 0), [9, 8, 7, 255]);
        assert_eq!(pixel(&frame, 4, 3, 1), [9, 8, 7, 255]);
    }

    #[test]
    fn side_by_side_pixels_do_not_cross_the_join() {
        let monitors = vec![mono("l", 0, 0, 4, 4), mono("r", 4, 0, 4, 4)];
        let layout = layout_monitors(&monitors, OutputLimits::default()).unwrap();
        let red = solid(4, 4, [255, 0, 0, 255]);
        let blue = solid(4, 4, [0, 0, 255, 255]);
        let frame = render_frame(
            &layout,
            &[
                FramePixels {
                    id: "l",
                    width: 4,
                    height: 4,
                    rgba: &red,
                },
                FramePixels {
                    id: "r",
                    width: 4,
                    height: 4,
                    rgba: &blue,
                },
            ],
        )
        .unwrap();
        assert_eq!(pixel(&frame, 8, 3, 2)[0], 255);
        assert_eq!(pixel(&frame, 8, 4, 2)[2], 255);
        assert_eq!(pixel(&frame, 8, 3, 2)[2], 0);
    }

    #[test]
    fn output_size_is_what_gets_allocated() {
        let mut layout = layout_monitors(&[mono("only", 0, 0, 100, 100)], OutputLimits::default()).unwrap();
        layout.output_width = 50;
        layout.output_height = 50;
        let src = solid(100, 100, [1, 2, 3, 255]);
        let frame = render_frame(
            &layout,
            &[FramePixels {
                id: "only",
                width: 100,
                height: 100,
                rgba: &src,
            }],
        )
        .unwrap();
        assert_eq!(frame.len(), 50 * 50 * 4);
    }
}
