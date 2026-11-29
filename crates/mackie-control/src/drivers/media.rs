//! Responsibility: drives whatever player macOS has in control, through the media keys.
//! The `media` driver names no app: it presses the keyboard's play/pause, next and previous keys, and macOS
//! routes them to the player it has in Now Playing -- Spotify, Music, a browser tab, Deezer...
//!
//! Measured on macOS 26.1 (2026-11-28, `docs/media-keys.md`): a system-defined key event posted to the HID
//! event tap reaches Music.app, Spotify and YouTube in Chrome. MediaRemote (the private Now Playing
//! framework) neither answers what is playing nor obeys a command from this process, so there is no player
//! state for the lamps and no stop.

use super::{unsupported, Driver, Result, Unsupported};

/// The keys macOS has. There is no stop key and no pause-only key: play/pause toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
}

impl MediaKey {
    /// NX_KEYTYPE_* from IOKit's ev_keymap.h.
    pub fn nx_code(self) -> i64 {
        match self {
            MediaKey::PlayPause => 16,
            MediaKey::Next => 17,
            MediaKey::Previous => 18,
        }
    }

    /// The command names a profile can give, including the `app` driver's, so a profile moves from `app` to
    /// `media` by changing the driver alone.
    pub fn from_command(name: &str) -> Option<Self> {
        match name.trim() {
            "playpause" | "play" | "toggle" => Some(MediaKey::PlayPause),
            "next" | "next track" => Some(MediaKey::Next),
            "previous" | "previous track" => Some(MediaKey::Previous),
            _ => None,
        }
    }
}

/// Presses one media key (down and up), or says why it could not.
pub type PressKey = Box<dyn Fn(MediaKey) -> std::result::Result<(), String> + Send>;

pub struct Media {
    press: PressKey,
}

impl Media {
    pub fn new() -> Self {
        Self::with(Box::new(system::press))
    }

    pub fn with(press: PressKey) -> Self {
        Media { press }
    }

    fn press(&self, key: MediaKey) -> Result<()> {
        (self.press)(key).map_err(|e| Unsupported(format!("media: {e}")))
    }
}

impl Default for Media {
    fn default() -> Self {
        Self::new()
    }
}

impl Driver for Media {
    fn name(&self) -> &str {
        "media"
    }

    /// The new state is unknown -- macOS does not say what is playing -- so the lamp a toggle sets is only a
    /// press acknowledgement.
    fn toggle(&mut self, _target: &str) -> Result<bool> {
        self.press(MediaKey::PlayPause)?;
        Ok(true)
    }

    fn command(&mut self, _target: &str, name: &str) -> Result<()> {
        match MediaKey::from_command(name) {
            Some(key) => self.press(key),
            None => unsupported(format!(
                "media: no media key for '{name}' (macOS has play/pause, next and previous; no stop or pause-only)"
            )),
        }
    }

    // `playing` keeps the default None: MediaRemote answered nothing on macOS 26.1 (2026-11-28).
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{c_char, c_void};

    use super::MediaKey;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NsPoint {
        x: f64,
        y: f64,
    }

    type Id = *mut c_void;
    type Sel = *mut c_void;

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventPost(tap: u32, event: *mut c_void);
        fn CGPreflightPostEventAccess() -> bool;
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    const NS_SYSTEM_DEFINED: u64 = 14;
    const AUX_CONTROL_BUTTONS: i16 = 8;
    const HID_EVENT_TAP: u32 = 0;

    type OtherEvent = unsafe extern "C" fn(Id, Sel, u64, NsPoint, u64, f64, i64, Id, i16, i64, i64) -> Id;
    type GetPtr = unsafe extern "C" fn(Id, Sel) -> *mut c_void;

    pub fn press(key: MediaKey) -> Result<(), String> {
        // SAFETY: CGPreflightPostEventAccess has no preconditions.
        if !unsafe { CGPreflightPostEventAccess() } {
            return Err("macOS does not let this process post key events: allow mackie in System Settings > \
                        Privacy & Security > Accessibility"
                .into());
        }
        for down in [true, false] {
            post(key, down)?;
        }
        Ok(())
    }

    fn post(key: MediaKey, down: bool) -> Result<(), String> {
        let state: i64 = if down { 0xa } else { 0xb };
        let data1 = (key.nx_code() << 16) | (state << 8);
        // SAFETY: NSEvent and the two selectors exist in every AppKit since 10.5; objc_msgSend is cast to
        // the exact signature of each method it calls, the autorelease pool is pushed and popped on this
        // thread around the only autoreleased object, and the CGEvent is retained by that NSEvent until the
        // pool pops, after CGEventPost has copied it.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let class = objc_getClass(c"NSEvent".as_ptr());
            let make: OtherEvent = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let event = make(
                class,
                sel_registerName(
                    c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:"
                        .as_ptr(),
                ),
                NS_SYSTEM_DEFINED,
                NsPoint { x: 0.0, y: 0.0 },
                (state << 8) as u64,
                0.0,
                0,
                std::ptr::null_mut(),
                AUX_CONTROL_BUTTONS,
                data1,
                -1,
            );
            let result = if event.is_null() {
                Err("AppKit did not build the key event".to_string())
            } else {
                let get: GetPtr = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                let cg = get(event, sel_registerName(c"CGEvent".as_ptr()));
                if cg.is_null() {
                    Err("AppKit gave no CGEvent for the key event".to_string())
                } else {
                    CGEventPost(HID_EVENT_TAP, cg);
                    Ok(())
                }
            };
            objc_autoreleasePoolPop(pool);
            result
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::MediaKey;

    pub fn press(_key: MediaKey) -> Result<(), String> {
        Err("media keys are only driven on macOS".into())
    }
}
