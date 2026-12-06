//! Optional screen awareness.
//!
//! When the user turns it on, the partner occasionally looks at the active
//! window (or its monitor as a fallback), downscales the capture, and attaches
//! it to a vision-capable LLM request. Capturing is opt-in because the image
//! leaves the machine with the same API key used for chat.
//!
//! Windows uses GDI `StretchBlt` to capture and downscale in one step, then the
//! `image` crate encodes a JPEG. Other platforms report `SUPPORTED = false` and
//! keep the feature hidden behind the same settings row.

use crate::platform::WindowRect;

/// Whether this build can capture the screen for the model.
pub const SUPPORTED: bool = cfg!(windows);

/// The largest JPEG width sent to the model. 1152 px keeps terminal/code text
/// readable while staying well below the provider's image limits.
const MAX_WIDTH: f64 = 1152.0;
const MAX_HEIGHT: f64 = 720.0;

/// Reject tiny crops (a stray dialog) so the model gets useful context.
const MIN_WIDTH: i32 = 160;
const MIN_HEIGHT: i32 = 120;

pub struct Frame {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
}

/// Capture `region` (usually the last active window), clamped to `monitor`.
/// When `region` is missing or too small, the monitor itself is captured.
///
/// This runs on the caller's thread. It takes roughly a few dozen milliseconds,
/// so callers should only invoke it while the overlay is idle.
pub fn capture(region: Option<WindowRect>, monitor: Option<WindowRect>) -> Result<Frame, String> {
    #[cfg(windows)]
    {
        win32::capture(region, monitor)
    }
    #[cfg(not(windows))]
    {
        let _ = (region, monitor);
        Err("screen capture is not available on this platform".to_owned())
    }
}

/// Capture on a worker thread. The caller polls the receiver from the event
/// loop, so a slow GPU readback or JPEG encode never blocks animation.
pub fn capture_async(
    region: Option<WindowRect>,
    monitor: Option<WindowRect>,
) -> std::sync::mpsc::Receiver<Result<Frame, String>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(capture(region, monitor));
    });
    receiver
}

fn source_region(region: Option<WindowRect>, monitor: Option<WindowRect>) -> Option<WindowRect> {
    let usable = |rect: WindowRect| {
        rect.right - rect.left >= MIN_WIDTH && rect.bottom - rect.top >= MIN_HEIGHT
    };
    if let Some(monitor) = monitor {
        if let Some(region) = region.and_then(|region| intersect(region, monitor))
            && usable(region)
        {
            return Some(region);
        }
        return usable(monitor).then_some(monitor);
    }
    region.filter(|rect| usable(*rect))
}

fn intersect(a: WindowRect, b: WindowRect) -> Option<WindowRect> {
    let rect = WindowRect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
}

fn target_size(width: i32, height: i32) -> (u32, u32) {
    let width = width.max(1) as f64;
    let height = height.max(1) as f64;
    let scale = (MAX_WIDTH / width).min(MAX_HEIGHT / height).min(1.0);
    (
        (width * scale).round().max(1.0) as u32,
        (height * scale).round().max(1.0) as u32,
    )
}

#[cfg(windows)]
mod win32 {
    use std::mem::size_of;

    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HALFTONE, HGDIOBJ, ReleaseDC,
        SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
    };

    use super::{Frame, WindowRect, source_region, target_size};

    pub fn capture(
        region: Option<WindowRect>,
        monitor: Option<WindowRect>,
    ) -> Result<Frame, String> {
        let source = source_region(region, monitor)
            .ok_or_else(|| "no usable screen region for capture".to_owned())?;
        let (width, height) = target_size(source.right - source.left, source.bottom - source.top);

        let mut bgra = unsafe { capture_bgra(source, width, height)? };
        // GDI hands back BGRA; the encoder wants RGB.
        let (pixels, _) = bgra.as_chunks_mut::<4>();
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        for pixel in pixels {
            pixel.swap(0, 2);
            rgb.extend_from_slice(&pixel[..3]);
        }

        let mut jpeg = Vec::new();
        {
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 74);
            encoder
                .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
                .map_err(|err| format!("encode screen JPEG: {err}"))?;
        }
        tracing::debug!(
            source = ?(source.left, source.top, source.right, source.bottom),
            width,
            height,
            bytes = jpeg.len(),
            "captured screen for vision"
        );
        Ok(Frame {
            data_url: format!("data:image/jpeg;base64,{}", super::base64(&jpeg)),
            width,
            height,
        })
    }

    /// Stretch the requested desktop rectangle into a top-down BGRA buffer.
    unsafe fn capture_bgra(source: WindowRect, width: u32, height: u32) -> Result<Vec<u8>, String> {
        let screen = unsafe { GetDC(0) };
        if screen == 0 {
            return Err("GetDC failed".to_owned());
        }
        let mem = unsafe { CreateCompatibleDC(screen) };
        if mem == 0 {
            unsafe { ReleaseDC(0, screen) };
            return Err("CreateCompatibleDC failed".to_owned());
        }
        let bitmap = unsafe { CreateCompatibleBitmap(screen, width as i32, height as i32) };
        if bitmap == 0 {
            unsafe {
                DeleteDC(mem);
                ReleaseDC(0, screen);
            }
            return Err("CreateCompatibleBitmap failed".to_owned());
        }

        let previous = unsafe { SelectObject(mem, bitmap as HGDIOBJ) };
        let stretched = if previous != 0 {
            unsafe { SetStretchBltMode(mem, HALFTONE) };
            unsafe {
                StretchBlt(
                    mem,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    screen,
                    source.left,
                    source.top,
                    source.right - source.left,
                    source.bottom - source.top,
                    SRCCOPY,
                )
            }
        } else {
            0
        };
        // GetDIBits requires the bitmap to be deselected from the DC.
        if previous != 0 {
            unsafe { SelectObject(mem, previous) };
        }

        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width as i32;
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;

        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        let copied = if stretched != 0 {
            unsafe {
                GetDIBits(
                    mem,
                    bitmap,
                    0,
                    height,
                    bgra.as_mut_ptr().cast(),
                    &mut info,
                    DIB_RGB_COLORS,
                )
            }
        } else {
            0
        };

        unsafe {
            DeleteObject(bitmap as HGDIOBJ);
            DeleteDC(mem);
            ReleaseDC(0, screen);
        }

        if stretched == 0 {
            return Err("StretchBlt failed".to_owned());
        }
        if copied == 0 {
            return Err("GetDIBits failed".to_owned());
        }
        Ok(bgra)
    }
}

/// Minimal base64 encoder so the image URL needs no extra dependency.
fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((value >> 18) & 63) as usize] as char);
        out.push(TABLE[((value >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((value >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(value & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn target_size_preserves_aspect_and_caps_long_edges() {
        assert_eq!(target_size(1920, 1080), (1152, 648));
        assert_eq!(target_size(3840, 2160), (1152, 648));
        assert_eq!(target_size(800, 600), (800, 600));
        assert_eq!(target_size(1000, 2000), (360, 720));
        assert_eq!(target_size(1, 1), (1, 1));
    }

    #[test]
    fn clamps_region_to_monitor_and_falls_back() {
        let monitor = WindowRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let window = WindowRect {
            left: -100,
            top: 40,
            right: 900,
            bottom: 700,
        };
        assert_eq!(
            source_region(Some(window), Some(monitor)),
            Some(WindowRect {
                left: 0,
                top: 40,
                right: 900,
                bottom: 700,
            })
        );

        let tiny = WindowRect {
            left: 10,
            top: 10,
            right: 60,
            bottom: 50,
        };
        assert_eq!(source_region(Some(tiny), Some(monitor)), Some(monitor));
        assert_eq!(source_region(None, Some(monitor)), Some(monitor));
        assert_eq!(source_region(None, None), None);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "captures the live desktop for a manual smoke test"]
    fn captures_the_live_desktop() {
        let monitor = crate::platform::foreground_geometry()
            .and_then(|geometry| geometry.monitor)
            .unwrap_or(WindowRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            });
        let frame = capture(None, Some(monitor)).expect("capture desktop");
        assert!(frame.data_url.starts_with("data:image/jpeg;base64,"));
        assert!(frame.width <= 1152);
        assert!(frame.height <= 720);
        eprintln!(
            "captured {}x{}, data URL {} bytes",
            frame.width,
            frame.height,
            frame.data_url.len()
        );
    }
}
