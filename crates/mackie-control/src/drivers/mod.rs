//! Responsibility: groups the fader drivers.
//! One driver per thing a fader can control. Each speaks its own dialect; the bridge only ever calls the
//! [`Driver`] interface.
//!
//! A driver that cannot do something answers [`Unsupported`] -- the bridge turns that into a warning,
//! never a crash.

use std::collections::BTreeMap;

use crate::profile::Destination;

pub mod hd8;
pub mod mac;
pub mod media;
pub mod openrig;
pub mod pedal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

pub type Result<T> = std::result::Result<T, Unsupported>;

pub fn unsupported<T>(msg: impl Into<String>) -> Result<T> {
    Err(Unsupported(msg.into()))
}

/// A fader a live bank has right now, as the driver hands it over.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveFader {
    pub target: String,
    pub label: String,
    pub group: String,
    pub mute: Option<String>,
    /// What the eight knobs turn while this fader's S has selected it: a pedal block's parameters, in
    /// order. Empty: S solos the fader, as on any bank.
    pub knobs: Vec<LiveKnob>,
}

/// One knob of a selected live fader.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveKnob {
    pub target: String,
    pub label: String,
}

/// Targets are `""` when the profile names none.
pub trait Driver: Send {
    fn name(&self) -> &str;

    /// Buttons this driver knows what to do with, as (button, command). The bridge uses these when the
    /// profile says nothing, so a profile does not have to repeat what a driver already knows. "scene" is
    /// special: it means load_scene(), everything else goes to command().
    fn buttons(&self) -> &'static [(&'static str, &'static str)] {
        buttons(self.name())
    }

    /// The faders of a bank the device decides while it runs -- for gear whose channels change with what is
    /// loaded (an OpenRig project). A default bank with `live: which` asks this instead of listing faders.
    fn live_faders(&mut self, _which: &str) -> Result<BTreeMap<u32, LiveFader>> {
        unsupported(format!("{}: live faders", self.name()))
    }

    /// 0..1, or None when the driver cannot read it back.
    fn read(&mut self, target: &str) -> Result<Option<f64>> {
        unsupported(format!("{}: read {target}", self.name()))
    }

    fn write(&mut self, target: &str, _value: f64) -> Result<()> {
        unsupported(format!("{}: write {target}", self.name()))
    }

    /// Turn a knob by `detents` the driver's own way, for a value whose range nobody knows (an MK-300
    /// knob moves one raw unit per detent). Some(what to show) when it did; None: the bridge reads, adds
    /// [`crate::bridge::STEP`] per detent and writes, as for any target.
    fn nudge(&mut self, _target: &str, _detents: i32) -> Result<Option<String>> {
        Ok(None)
    }

    /// The new state.
    fn toggle(&mut self, target: &str) -> Result<bool> {
        unsupported(format!("{}: toggle {target}", self.name()))
    }

    /// Run a named command (play, next track, ...).
    fn command(&mut self, _target: &str, name: &str) -> Result<()> {
        unsupported(format!("{}: command '{name}'", self.name()))
    }

    /// True while the target is playing, False while it is not, None when there is nothing to ask -- the
    /// app is closed, or the driver has no player at all. The lamps of a transport button follow this.
    fn playing(&mut self, _target: &str) -> Result<Option<bool>> {
        Ok(None)
    }

    /// On/off settings of the device itself, as (label, target): the panel shows them on the bank of this
    /// device, reads them with read() and flips them with toggle().
    fn switches(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// Whether the target exists in the mode the device is in now: the HD 8's aux buses do not in Mixer
    /// Bypass. The panel hides a fader whose target is not there. Asked off the MIDI thread.
    fn available(&mut self, _target: &str) -> bool {
        true
    }

    fn scenes(&mut self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// The index of the scene the device has loaded right now, or None when it cannot say -- the HD 8
    /// cannot (measured 2026-09-22).
    fn current_scene(&mut self) -> Result<Option<usize>> {
        Ok(None)
    }

    fn load_scene(&mut self, _index: usize) -> Result<()> {
        unsupported(format!("{}: scenes", self.name()))
    }

    /// Whether the device is there now, for a device with no MIDI port to look for ([`port_hint`]). None:
    /// it is always there (the Mac). May block for a network timeout: it is asked off the MIDI thread.
    fn present(&mut self) -> Option<bool> {
        None
    }
}

/// Every driver a profile can name.
pub const KNOWN: [&str; 7] = ["hd8", "mac", "app", "media", "mk300", "ampero2", "openrig"];

pub fn build(name: &str) -> std::result::Result<Box<dyn Driver>, String> {
    Ok(match name {
        "hd8" => Box::new(hd8::Hd8::new()),
        "mac" => Box::new(mac::MacVolume::new()),
        "app" => Box::new(mac::AppVolume::new()),
        "media" => Box::new(media::Media::new()),
        "mk300" => Box::new(pedal::Mk300::new()),
        "ampero2" => Box::new(pedal::Ampero2::new()),
        "openrig" => Box::new(openrig::OpenRig::new()),
        _ => return Err(format!("unknown driver '{name}'; known: {}", KNOWN.join(", "))),
    })
}

/// The MIDI port a driver's device shows up as, when it has one: no such port, no device. Read without
/// building the driver, so asking never opens a connection to gear.
pub fn port_hint(name: &str) -> Option<&'static str> {
    match name {
        // Both HD 8 ports ("Quantum HD 8 Control", "Quantum HD 8 MIDI") were listed with it on (2026-11-28).
        "hd8" => Some("Quantum HD 8"),
        "mk300" => Some(mvave_mk300::mk300::PORT_HINT),
        "ampero2" => Some(hotone_ampero2::device::PORT_NAME),
        _ => None,
    }
}

/// A driver's buttons, without building it: reading them must not open a connection to gear.
pub fn buttons(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        "hd8" | "mk300" => &[("rec", "scene")], // R n loads the n-th stored scene
        // R1-R5 are the patch's five scenes; {n} is the button's channel, 1-based.
        "ampero2" => &[("rec", "scene {n}")],
        "app" => &[("play", "playpause"), ("stop", "pause"), ("forward", "next track"), ("rewind", "previous track")],
        // No stop: macOS has no stop key (2026-11-28, docs/media-keys.md).
        "media" => &[("play", "playpause"), ("forward", "next"), ("rewind", "previous")],
        _ => &[],
    }
}

/// One of a device's own banks, as a profile would write it.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultBank {
    pub name: String,
    pub live: Option<String>,
    /// A further page of the bank before it: same name, no tab of its own.
    pub continues: bool,
    pub faders: BTreeMap<u32, Destination>,
}

fn pages(name: &str) -> Vec<DefaultBank> {
    [(pedal::PAGE_1, false), (pedal::PAGE_2, true)]
        .into_iter()
        .map(|(live, continues)| DefaultBank {
            name: name.to_string(),
            live: Some(live.into()),
            continues,
            faders: BTreeMap::new(),
        })
        .collect()
}

/// The banks this device is worth on its own: the same gear has the same knobs in every rig, so the map
/// belongs to the driver. A profile that writes its own faders is never touched.
pub fn default_banks(name: &str) -> Vec<DefaultBank> {
    match name {
        "hd8" => hd8::default_banks(),
        // The blocks of the loaded preset, in chain order: eight on the first page, the rest and the preset
        // volume on the second page of the same bank (2026-11-28, issue #7).
        "mk300" => pages("MK-300"),
        "ampero2" => pages("AMPERO"),
        // One bank, two pages: the mixer's outputs, then its inputs. JoVee's mixer has no scenes, and a
        // scene list reading OUT / IN made João ask what scenes those were (2026-11-30).
        "openrig" => [("output", false), ("input", true)]
            .into_iter()
            .map(|(live, continues)| DefaultBank {
                name: "JoVee".into(),
                live: Some(live.into()),
                continues,
                faders: BTreeMap::new(),
            })
            .collect(),
        _ => Vec::new(),
    }
}
