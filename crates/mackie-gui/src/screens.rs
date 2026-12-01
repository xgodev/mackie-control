//! Responsibility: which screen the panel and the HUD open on -- the one under the mouse pointer.
//!
//! The menu bar icon does not say which screen was clicked: with three screens, tray-icon reported the
//! built-in screen's icon (x 2406, y 0) for clicks on every menu bar, so the panel always opened there
//! (2026-11-30, `~/Library/Logs/mackie-control.log`). The pointer is on the screen João is using.

/// A screen in points, in the global space macOS uses (origin at the top-left of the main screen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Screen {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    pub fn right(&self) -> f64 {
        self.x + self.width
    }
}

/// Index of the screen holding the point, if any.
pub fn under(screens: &[Screen], x: f64, y: f64) -> Option<usize> {
    screens.iter().position(|s| s.contains(x, y))
}

/// Left edge of a panel `width` wide on `target`, centred under where the icon sits on that screen.
///
/// Menu bar icons keep their distance from the right edge on every screen, so the icon's offset from its
/// own screen's right edge is where it sits on `target` too. The panel stays wholly on `target`.
pub fn panel_x(icon_screen: &Screen, icon_centre: f64, target: &Screen, width: f64, margin: f64) -> f64 {
    let centre = target.right() - (icon_screen.right() - icon_centre);
    (centre - width / 2.0).min(target.right() - width - margin).max(target.x + margin)
}

/// The mouse pointer in global points, or None where it cannot be read.
#[cfg(target_os = "macos")]
pub fn pointer() -> Option<(f64, f64)> {
    use std::ffi::c_void;

    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }
    // SAFETY: CGEventCreate with a null source returns a new event (or null) that we own; it is read
    // once and released once, and never used after.
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let p = CGEventGetLocation(event);
        CFRelease(event);
        Some((p.x, p.y))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn pointer() -> Option<(f64, f64)> {
    None
}
