//! Responsibility: the data the bridge and the GUI hand each other.
//!
//! Pure data, with no driver, MIDI or UI behind it, so the GUI crates can depend on it without pulling in
//! the bridge, and the bridge without pulling in the GUI.

pub mod draft;

/// One fader or knob as the panel draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub fader: u32,
    pub label: String,
    /// 0..1 along the fader's travel, or None when the gear cannot say.
    pub value: Option<f64>,
    pub muted: bool,
    pub soloed: bool,
}

/// An on/off setting of the bank's device itself (the HD 8's Mixer Bypass), as the panel draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    pub label: String,
    /// None when the device cannot say right now.
    pub on: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub banks: Vec<String>,
    pub bank: usize,
    pub scenes: Vec<String>,
    pub scene: Option<usize>,
    pub strips: Vec<Strip>,
    pub knobs: Vec<Strip>,
    /// The transport buttons bound in this bank, globals included, in the profile's order.
    pub transport: Vec<String>,
    /// The target the transport drives (an app name), when one is bound.
    pub player: Option<String>,
    pub playing: Option<bool>,
    /// The device's own switches, in the driver's order.
    pub switches: Vec<Switch>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Level(f64),
    On(bool),
    /// A bank or a scene was picked; the label names it.
    Picked,
}

/// Something the surface just did, as the HUD shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// Where: "UC · FADER 2", "KNOB 1", "BANK", "SCENE".
    pub place: String,
    pub label: String,
    pub reading: Reading,
}

/// What the panel asks the bridge to do. Faders and knobs are numbered from 1, as on the surface.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Bank(usize),
    Fader(u32, f64),
    Mute(u32),
    Solo(u32),
    Scene(usize),
    Transport(String),
    Knob(u32, f64),
    /// Flip the bank device's switch at this position in [`Snapshot::switches`].
    Switch(usize),
}
