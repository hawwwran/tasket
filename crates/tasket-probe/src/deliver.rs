//! What becomes of a pick once the window's screenshot is taken: the widget is cut out of it
//! with a margin, as the extension cuts an element, and the capture goes with it to the
//! server that asked, or into files when no server is linked. Blocking: each toolkit runs it
//! off its own event loop.

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::capture::Capture;
use crate::link::Link;

/// Kept around the widget in the cropped screenshot, in logical pixels, as the extension
/// keeps 32 CSS pixels.
const MARGIN: f32 = 32.0;

/// A screenshot: rows of RGBA physical pixels.
pub(crate) struct Shot {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
    /// Physical pixels to a logical one.
    pub(crate) scale_factor: f32,
}

impl Shot {
    /// The part `width` by `height` from (`left`, `top`); None when it is empty or does not
    /// fit.
    fn crop(&self, left: u32, top: u32, width: u32, height: u32) -> Option<Shot> {
        let row = self.width as usize * 4;
        let fits = width > 0
            && height > 0
            && left
                .checked_add(width)
                .is_some_and(|right| right <= self.width)
            && top
                .checked_add(height)
                .is_some_and(|bottom| bottom <= self.height)
            && self.rgba.len() == row * self.height as usize;
        if !fits {
            return None;
        }
        let wide = width as usize * 4;
        let mut rgba = Vec::with_capacity(wide * height as usize);
        for y in top..top + height {
            let start = y as usize * row + left as usize * 4;
            rgba.extend_from_slice(&self.rgba[start..start + wide]);
        }
        Some(Shot {
            width,
            height,
            rgba,
            scale_factor: self.scale_factor,
        })
    }
}

/// Sends the pick to `link`'s server, or writes it into files without one. What to tell
/// the user either way.
pub(crate) fn deliver(
    capture: &Capture,
    shot: &Shot,
    link: Option<&Link>,
) -> Result<String, String> {
    match link {
        Some(link) => {
            send(link, capture, shot).map_err(|err| format!("the pick was not sent: {err}"))
        }
        None => write(capture, shot)
            .map(|folder| format!("the pick is in {}", folder.display()))
            .map_err(|err| format!("the pick was not written: {err}")),
    }
}

/// The capture with the screenshot's scale factor, and the widget cut out of the
/// screenshot with a margin.
fn cut(capture: &Capture, shot: &Shot) -> Result<(Capture, Shot), String> {
    let mut capture = capture.clone();
    capture.set_scale_factor(shot.scale_factor);
    let scale = shot.scale_factor;
    let bounds = capture.bounds();
    let edge = |logical: f32, most: u32| ((logical * scale).round().max(0.0) as u32).min(most);
    let left = edge(bounds.x - MARGIN, shot.width);
    let top = edge(bounds.y - MARGIN, shot.height);
    let right = edge(bounds.x + bounds.width + MARGIN, shot.width);
    let bottom = edge(bounds.y + bounds.height + MARGIN, shot.height);
    let widget = shot
        .crop(
            left,
            top,
            right.saturating_sub(left),
            bottom.saturating_sub(top),
        )
        .ok_or("the widget is not in the window's screenshot")?;
    Ok((capture, widget))
}

fn send(link: &Link, capture: &Capture, shot: &Shot) -> Result<String, String> {
    let (capture, widget) = cut(capture, shot)?;
    let png = encode(&widget).map_err(|err| format!("encoding the screenshot: {err}"))?;
    let capture = serde_json::to_value(&capture).map_err(|err| err.to_string())?;
    link.send(&capture, &png)
}

/// The capture as JSON, the window's screenshot and the widget's.
fn write(capture: &Capture, shot: &Shot) -> Result<PathBuf, String> {
    let (capture, widget) = cut(capture, shot)?;
    let folder = folder()?;
    save_png(&folder.join("widget.png"), &widget)?;
    save_png(&folder.join("window.png"), shot)?;
    let json = serde_json::to_vec_pretty(&capture).map_err(|err| err.to_string())?;
    let path = folder.join("capture.json");
    std::fs::write(&path, json).map_err(|err| format!("writing {}: {err}", path.display()))?;
    Ok(folder)
}

/// A folder for each pick, under the runtime dir, which only the user can read.
/// No folder shared with other users, such as `/tmp`, where another could set one up first.
fn folder() -> Result<PathBuf, String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or("XDG_RUNTIME_DIR is not set: there is no folder of the user's own to write to")?;
    let base = PathBuf::from(runtime).join("tasket-probe");
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let folder = base.join(format!("{}-{millis}", std::process::id()));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&folder)
        .map_err(|err| format!("making {}: {err}", folder.display()))?;
    Ok(folder)
}

fn save_png(path: &Path, shot: &Shot) -> Result<(), String> {
    let failed = |err: &dyn Display| format!("writing {}: {err}", path.display());
    let png = encode(shot).map_err(|err| failed(&err))?;
    std::fs::write(path, png).map_err(|err| failed(&err))
}

fn encode(shot: &Shot) -> Result<Vec<u8>, png::EncodingError> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, shot.width, shot.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&shot.rgba)?;
    writer.finish()?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Builder, Kind, Rect};

    /// A screenshot whose every pixel tells where it is: red is x, green is y.
    fn numbered(width: u32, height: u32, scale_factor: f32) -> Shot {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend([x as u8, y as u8, 0, 255]);
            }
        }
        Shot {
            width,
            height,
            rgba,
            scale_factor,
        }
    }

    fn capture_of(bounds: Rect) -> Capture {
        let mut builder = Builder::default();
        builder.report(Kind::Container, None, bounds, None);
        let scene = builder.finish();
        Capture::new(&scene, &[0], (100.0, 100.0), "test").unwrap()
    }

    #[test]
    fn the_widget_is_cut_out_with_a_margin_in_physical_pixels() {
        // At a scale of 2, a widget at (40, 40) of 10 by 5 keeps 32 around it: from
        // (8, 8) to (82, 77) logical, (16, 16) to (164, 154) physical.
        let shot = numbered(200, 200, 2.0);
        let (capture, widget) = cut(&capture_of(Rect::new(40.0, 40.0, 10.0, 5.0)), &shot).unwrap();
        assert_eq!((widget.width, widget.height), (148, 138));
        assert_eq!(&widget.rgba[..4], [16, 16, 0, 255]);
        let json = serde_json::to_value(&capture).unwrap();
        assert_eq!(json["window"]["scale_factor"], 2.0);

        // Near the window's corner the margin stops at its edges.
        let (_, corner) = cut(&capture_of(Rect::new(0.0, 0.0, 10.0, 10.0)), &shot).unwrap();
        assert_eq!((corner.width, corner.height), (84, 84));
        assert_eq!(&corner.rgba[..4], [0, 0, 0, 255]);
        let last = corner.rgba.len() - 4;
        assert_eq!(&corner.rgba[last..], [83, 83, 0, 255]);
    }

    #[test]
    fn a_widget_outside_the_screenshot_is_not_cut() {
        let shot = numbered(50, 50, 1.0);
        let far = capture_of(Rect::new(500.0, 500.0, 10.0, 10.0));
        assert!(cut(&far, &shot).is_err());
        let short = Shot {
            rgba: vec![0; 4],
            ..numbered(2, 2, 1.0)
        };
        assert!(
            short.crop(0, 0, 1, 1).is_none(),
            "fewer pixels than its size"
        );
    }
}
