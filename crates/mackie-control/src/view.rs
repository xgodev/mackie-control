//! Responsibility: the bridge's facts and the snapshot built from them for the GUI.
//!
//! Three things cross between the bridge thread and the panel:
//!
//! - [`Facts`]: what only the bridge knows (bank, solo, which targets it zeroed, which scene). Cheap: no
//!   driver is asked, so the bridge thread can publish it on every tick.
//! - [`Snapshot`]: the facts plus the values, read by [`snapshot`] on a thread of its own with drivers of
//!   its own -- a read can cost 117 ms (Spotify through AppleScript) and the MIDI thread never waits on one.
//! - [`Change`]: what the surface just did, for the HUD; and [`Command`]: what the panel asks the bridge.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use crate::bridge::Factory;
use crate::describe::most_common;
use crate::drivers::Driver;
use crate::profile::{Destination, Profile};
use mackie_view::{Snapshot, Strip, Switch};

/// What only the bridge knows about the bank on screen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Facts {
    pub bank: usize,
    /// The faders of the bank on screen, globals included: a live bank's are the ones its driver handed over.
    pub faders: BTreeMap<u32, Destination>,
    pub soloed: Option<u32>,
    /// Targets muted by zeroing them, because they have no mute parameter.
    pub zeroed: Vec<String>,
    pub scene: Option<usize>,
    /// The banks on show, as profile indexes: a device that is off has no tab. Empty: all of them.
    pub visible: Vec<usize>,
    /// The parameters of the pedal block S selected: while there are any, they are the knobs.
    pub knobs: BTreeMap<u32, Destination>,
}

pub type Drivers = HashMap<String, Box<dyn Driver>>;

fn driver<'a>(name: &str, drivers: &'a mut Drivers, factory: &mut Factory) -> Option<&'a mut Box<dyn Driver>> {
    if !drivers.contains_key(name) {
        drivers.insert(name.to_string(), factory(name).ok()?);
    }
    drivers.get_mut(name)
}

/// The value along the fader's travel: the destination's range mapped back onto 0..1.
fn read(dest: &Destination, drivers: &mut Drivers, factory: &mut Factory) -> Option<f64> {
    let raw = driver(&dest.driver, drivers, factory)?.read(dest.target()).ok()??;
    let (low, high) = dest.range;
    Some(((raw - low) / (high - low)).clamp(0.0, 1.0))
}

/// Builds a factory of its own, for a thread that must not share the reader's drivers.
pub type FactoryMaker = Arc<dyn Fn() -> Factory + Send + Sync>;

/// The scene names of each device. A pedal takes seconds to list them (MK-300: 160 slot reads, 9 s measured
/// 2026-11-29), and while the panel waited on that the tab clicked did not light and nothing on screen moved.
/// In the background, they are read on a thread of their own, with a driver of its own, and the panel shows
/// none until they are in.
pub struct SceneNames {
    background: Option<FactoryMaker>,
    /// Per driver: Some(names) once read, None while a thread reads them. A failed read leaves no entry,
    /// so the next snapshot tries again.
    got: Arc<Mutex<HashMap<String, Option<Vec<String>>>>>,
}

impl Default for SceneNames {
    /// Read in place: the snapshot waits for them.
    fn default() -> Self {
        SceneNames { background: None, got: Arc::default() }
    }
}

impl SceneNames {
    pub fn background(make: FactoryMaker) -> Self {
        SceneNames { background: Some(make), got: Arc::default() }
    }

    fn of(&mut self, name: &str, drivers: &mut Drivers, factory: &mut Factory) -> Vec<String> {
        let Some(make) = &self.background else {
            return driver(name, drivers, factory).and_then(|d| d.scenes().ok()).unwrap_or_default();
        };
        let mut got = self.got.lock().unwrap_or_else(|e| e.into_inner());
        match got.get(name) {
            Some(Some(names)) => return names.clone(),
            Some(None) => return Vec::new(),
            None => {}
        }
        got.insert(name.to_string(), None);
        let (make, slot, name) = (make.clone(), self.got.clone(), name.to_string());
        std::thread::spawn(move || {
            let read = make()(&name).ok().and_then(|mut d| d.scenes().ok());
            let mut got = slot.lock().unwrap_or_else(|e| e.into_inner());
            match read {
                Some(names) => got.insert(name, Some(names)),
                None => got.remove(&name),
            };
        });
        Vec::new()
    }
}

/// The facts plus every value the panel shows. Asks the gear, so it runs off the MIDI thread.
pub fn snapshot(profile: &Profile, facts: &Facts, drivers: &mut Drivers, factory: &mut Factory) -> Snapshot {
    snapshot_with(profile, facts, drivers, factory, &mut SceneNames::default())
}

/// [`snapshot`], with the scene names from `names`.
pub fn snapshot_with(
    profile: &Profile,
    facts: &Facts,
    drivers: &mut Drivers,
    factory: &mut Factory,
    names: &mut SceneNames,
) -> Snapshot {
    let bank = profile.bank(facts.bank as i64);
    let shown: Vec<usize> =
        if facts.visible.is_empty() { (0..profile.banks.len()).collect() } else { facts.visible.clone() };
    let head = profile.head(facts.bank);
    let present: Vec<(u32, &Destination)> = facts
        .faders
        .iter()
        .filter(|(_, dest)| driver(&dest.driver, drivers, factory).is_none_or(|d| d.available(dest.target())))
        .map(|(&n, dest)| (n, dest))
        .collect();
    let strips = present
        .into_iter()
        .map(|(n, dest)| {
            let muted = match &dest.mute {
                Some(mute) => driver(&dest.driver, drivers, factory)
                    .and_then(|d| d.read(mute).ok().flatten())
                    .is_some_and(|v| v >= 0.5),
                None => facts.zeroed.iter().any(|t| t == dest.target()),
            };
            let value = read(dest, drivers, factory);
            Strip { fader: n, label: dest.label.clone(), value, muted, soloed: facts.soloed == Some(n) }
        })
        .collect();
    let mut encoders = bank.encoders.clone();
    encoders.extend(profile.globals.encoders.clone());
    if !facts.knobs.is_empty() {
        encoders = facts.knobs.clone();
    }
    let knobs = encoders
        .iter()
        .map(|(&n, dest)| Strip {
            fader: n,
            label: dest.label.clone(),
            value: read(dest, drivers, factory),
            muted: false,
            soloed: false,
        })
        .collect();
    let mut bound = bank.transport.clone();
    for (kind, cmd) in &profile.globals.transport {
        match bound.iter_mut().find(|(k, _)| k == kind) {
            Some(b) => b.1 = cmd.clone(),
            None => bound.push((kind.clone(), cmd.clone())),
        }
    }
    let first = bound.first().map(|(_, c)| c.clone());
    let playing = first.as_ref().and_then(|c| {
        driver(&c.driver, drivers, factory).and_then(|d| d.playing(c.target.as_deref().unwrap_or("")).ok().flatten())
    });
    let device = bank.driver.clone().or_else(|| most_common(facts.faders.values().map(|d| d.driver.as_str())));
    let scenes = if bank.scenes.is_empty() {
        device.as_ref().map(|name| names.of(name, drivers, factory)).unwrap_or_default()
    } else {
        bank.scenes.clone()
    };
    let switches = device
        .and_then(|name| driver(&name, drivers, factory))
        .map(|d| {
            d.switches()
                .iter()
                .map(|&(label, target)| Switch {
                    label: label.into(),
                    on: d.read(target).ok().flatten().map(|v| v >= 0.5),
                })
                .collect()
        })
        .unwrap_or_default();
    Snapshot {
        banks: shown.iter().filter_map(|&i| profile.banks.get(i)).map(|b| b.name.clone()).collect(),
        bank: shown.iter().position(|&i| i == head).unwrap_or(0),
        scenes,
        scene: facts.scene,
        strips,
        knobs,
        transport: bound.iter().map(|(k, _)| k.clone()).collect(),
        player: first.and_then(|c| c.target),
        playing,
        switches,
    }
}
