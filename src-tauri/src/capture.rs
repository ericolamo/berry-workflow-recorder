//! Live displays. Windows and macOS use xcap (GDI / CGWindowListCreateImage).
//! The pixels are placed by `recorder_core`, which is what the tests cover.

use recorder_core::{included_inputs, DisplayDesc, MonitorInput};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use recorder_core::stable_id;

pub struct OwnedFrame {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct Desktop {
    /// Every attached panel, including ones the user has excluded.
    descs: Vec<DisplayDesc>,
    /// Panels that are being recorded.
    inputs: Vec<MonitorInput>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    slots: Vec<(DisplayDesc, xcap::Monitor)>,
}

impl Desktop {
    /// Names and geometry only. The one-second poll uses this and does not grab pixels.
    pub fn list() -> Result<Vec<DisplayDesc>, String> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let found =
                xcap::Monitor::all().map_err(|err| format!("Could not list displays: {err}"))?;
            let mut descs = Vec::new();
            for monitor in found {
                if let Some(desc) = describe(&monitor, None) {
                    descs.push(desc);
                }
            }
            Ok(descs)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Err("Berry Workflow Recorder records on Windows and macOS.".into())
        }
    }

    pub fn open() -> Result<Self, String> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            #[cfg(target_os = "macos")]
            crate::mac_capture::refresh_displays();
            let found =
                xcap::Monitor::all().map_err(|err| format!("Could not list displays: {err}"))?;
            let mut slots = Vec::new();
            for monitor in found {
                let pixels = match grab_one(&monitor) {
                    Ok((width, height, _)) => Some((width, height)),
                    Err(err) => {
                        crate::logutil::log(&format!(
                            "a display could not be captured ({err}); keeping its place as a black region"
                        ));
                        None
                    }
                };
                let Some(desc) = describe(&monitor, pixels) else {
                    continue;
                };
                slots.push((desc, monitor));
            }
            let descs: Vec<DisplayDesc> = slots.iter().map(|(desc, _)| desc.clone()).collect();
            let inputs = included_inputs(&descs, &[]);
            Ok(Self {
                descs,
                inputs,
                slots,
            })
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Err("Berry Workflow Recorder records on Windows and macOS.".into())
        }
    }

    pub fn inputs(&self) -> &[MonitorInput] {
        &self.inputs
    }

    pub fn descriptions(&self) -> &[DisplayDesc] {
        &self.descs
    }

    /// Drop excluded panels from the recorded set. The full desk stays in
    /// `descriptions` so a later poll can see them come back.
    pub fn exclude(&mut self, excluded: &[String]) {
        self.inputs = included_inputs(&self.descs, excluded);
    }

    pub fn grab(&self) -> Vec<OwnedFrame> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let mut frames = Vec::new();
            for (desc, monitor) in &self.slots {
                let id = stable_id(desc, &self.descs);
                if !self.inputs.iter().any(|input| input.id == id) {
                    continue;
                }
                match grab_one(monitor) {
                    Ok((width, height, rgba))
                        if rgba.len() == width as usize * height as usize * 4 =>
                    {
                        frames.push(OwnedFrame {
                            id,
                            width,
                            height,
                            rgba,
                        });
                    }
                    Ok(_) => {
                        crate::logutil::log(&format!(
                            "display {id} returned a short frame; that region stays black"
                        ));
                    }
                    Err(err) => {
                        crate::logutil::log(&format!(
                            "display {id} capture failed ({err}); that region stays black"
                        ));
                    }
                }
            }
            frames
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Vec::new()
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn grab_one(monitor: &xcap::Monitor) -> Result<(u32, u32, Vec<u8>), String> {
    #[cfg(target_os = "macos")]
    {
        let id = monitor.id().map_err(|err| err.to_string())?;
        return crate::mac_capture::capture(id);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let image = monitor
            .capture_image()
            .map_err(|err| err.to_string())?;
        if image.width() == 0 || image.height() == 0 {
            return Err("empty image".into());
        }
        Ok((image.width(), image.height(), image.into_raw()))
    }
}

/// Every recorded monitor failed, or every captured frame is black.
pub fn all_failed_or_black(frames: &[OwnedFrame], expected: usize) -> bool {
    if expected == 0 {
        return false;
    }
    if frames.is_empty() {
        return true;
    }
    if frames.len() < expected {
        return frames.iter().all(|frame| buffer_is_black(&frame.rgba));
    }
    frames.iter().all(|frame| buffer_is_black(&frame.rgba))
}

fn buffer_is_black(rgba: &[u8]) -> bool {
    !rgba.is_empty()
        && rgba
            .chunks(4)
            .all(|pixel| pixel.len() == 4 && pixel[0] == 0 && pixel[1] == 0 && pixel[2] == 0)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn describe(monitor: &xcap::Monitor, pixels: Option<(u32, u32)>) -> Option<DisplayDesc> {
    let device = monitor.name().unwrap_or_else(|_| String::new());
    let friendly = monitor.friendly_name().unwrap_or_default();
    let name = if friendly.trim().is_empty() || friendly.starts_with("Unknown Monitor") {
        device
    } else {
        friendly
    };
    let handle = monitor.id().ok()?.to_string();
    let origin_x = monitor.x().ok()?;
    let origin_y = monitor.y().ok()?;
    let origin_width = monitor.width().ok()?;
    let origin_height = monitor.height().ok()?;
    if origin_width == 0 || origin_height == 0 {
        return None;
    }
    let (pixel_width, pixel_height) = pixels.unwrap_or_else(|| inferred_pixels(monitor, origin_width, origin_height));
    Some(DisplayDesc {
        name,
        handle,
        origin_x,
        origin_y,
        origin_width,
        origin_height,
        pixel_width,
        pixel_height,
    })
}

/// Windows `width`/`height` are already the current mode in physical pixels.
/// macOS bounds are in points, so the poll multiplies by the display scale
/// until a real capture replaces them.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn inferred_pixels(monitor: &xcap::Monitor, origin_width: u32, origin_height: u32) -> (u32, u32) {
    #[cfg(target_os = "macos")]
    {
        let scale = monitor.scale_factor().unwrap_or(1.0);
        if scale.is_finite() && scale > 0.0 {
            let width = (origin_width as f32 * scale).round().max(1.0) as u32;
            let height = (origin_height as f32 * scale).round().max(1.0) as u32;
            return (width.max(1), height.max(1));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = monitor;
    }
    (origin_width.max(1), origin_height.max(1))
}
