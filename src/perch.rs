//! Window-perch placement.
//!
//! The character stands on the top edge of the active window. Because most
//! windows sit too close to the top of the screen for a full-size character,
//! the character is scaled down to fit the space between the monitor top and
//! the window top. The overlay itself may extend above the screen; only the
//! scaled character needs to stay visible.

use crate::platform::WindowRect;

/// Approximate height of the visible character at scale 1.0 for a 640 px tall
/// overlay. Larger overlays scale the fitted model proportionally.
pub const CHARACTER_HEIGHT: f64 = 600.0;
/// Distance from the overlay's top edge to the character's soles at scale 1.0
/// for a 640 px tall overlay. The renderer scales the model around this point,
/// so it stays fixed while the character shrinks and the soles remain on the
/// window's top edge.
pub const FEET_FROM_TOP: f64 = 581.0;
/// Reference overlay height used by the two constants above.
pub const REFERENCE_HEIGHT: f64 = 640.0;
/// Do not perch when there is less room than this above the window.
pub const MIN_VISIBLE_ABOVE: f64 = 180.0;
pub const MIN_SCALE: f32 = 0.3;
pub const MAX_SCALE: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Desired outer position of the overlay window (top-left).
    pub x: f64,
    pub y: f64,
    /// Scale applied to the character so it fits above the window.
    pub scale: f32,
}

/// Compute where the overlay should sit to perch on `window`.
///
/// `overlay` is the overlay's physical size in pixels. Returns `None` when the
/// window is maximized, near the top edge, or otherwise has no usable space.
pub fn placement(
    window: WindowRect,
    monitor: WindowRect,
    overlay: (f64, f64),
) -> Option<Placement> {
    if overlay.0 <= 0.0 || overlay.1 <= 0.0 {
        return None;
    }
    let available = (window.top - monitor.top) as f64;
    if available < MIN_VISIBLE_ABOVE {
        return None;
    }
    // The renderer fits the model to the overlay, so a taller overlay draws a
    // taller character and the feet sit proportionally lower.
    let height_ratio = overlay.1 / REFERENCE_HEIGHT;
    let scale = (available / (CHARACTER_HEIGHT * height_ratio))
        .clamp(MIN_SCALE as f64, MAX_SCALE as f64) as f32;
    // Keep the character's center inside the monitor. The overlay may extend
    // past the screen edges, but the visible body should not.
    let margin = (overlay.0 * 0.5 * scale as f64).min(120.0);
    let min_center = monitor.left as f64 + margin;
    let max_center = (monitor.right as f64 - margin).max(min_center);
    let center = window.center_x().clamp(min_center, max_center);
    Some(Placement {
        x: center - overlay.0 * 0.5,
        y: window.top as f64 - FEET_FROM_TOP * height_ratio,
        scale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> WindowRect {
        WindowRect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn scales_to_fit_above_window() {
        let monitor = rect(0, 0, 1920, 1080);
        let window = rect(200, 500, 900, 900);
        let placement = placement(window, monitor, (640.0, 640.0)).expect("should perch");
        assert!((placement.scale - 500.0 / 600.0).abs() < 1e-4);
        // Center of the window is 550; overlay is 640 wide.
        assert!((placement.x - (550.0 - 320.0)).abs() < 1e-4);
        // Feet sit on the window's top edge.
        assert!((placement.y - (500.0 - FEET_FROM_TOP)).abs() < 1e-4);
    }

    #[test]
    fn rejects_window_too_close_to_top() {
        let monitor = rect(0, 0, 1920, 1080);
        let window = rect(200, 120, 900, 700);
        assert_eq!(placement(window, monitor, (640.0, 640.0)), None);
    }

    #[test]
    fn rejects_maximized_window() {
        let monitor = rect(0, 0, 1920, 1080);
        let window = rect(-8, -8, 1928, 1088);
        assert_eq!(placement(window, monitor, (640.0, 640.0)), None);
    }

    #[test]
    fn keeps_character_on_screen_at_edges() {
        let monitor = rect(0, 0, 1920, 1080);
        let window = rect(-300, 400, 100, 900);
        let placement = placement(window, monitor, (640.0, 640.0)).expect("should perch");
        // The character's center is clamped 120 px inside the monitor.
        assert!((placement.x + 320.0 - 120.0).abs() < 1e-4);
    }

    #[test]
    fn supports_secondary_monitor_coordinates() {
        let monitor = rect(1920, 0, 3840, 1080);
        let window = rect(2200, 600, 3000, 1000);
        let placement = placement(window, monitor, (640.0, 640.0)).expect("should perch");
        assert!(placement.x > 1920.0);
        assert!((placement.y - (600.0 - FEET_FROM_TOP)).abs() < 1e-4);
    }

    #[test]
    fn scales_with_overlay_height() {
        let monitor = rect(0, 0, 1920, 1080);
        let window = rect(200, 500, 900, 900);
        let placement = placement(window, monitor, (1280.0, 1280.0)).expect("should perch");
        // Twice the overlay height draws a twice-as-tall character, so the same
        // space above the window allows only half the scale.
        assert!((placement.scale - 500.0 / 1200.0).abs() < 1e-4);
        assert!((placement.y - (500.0 - FEET_FROM_TOP * 2.0)).abs() < 1e-4);
    }
}
