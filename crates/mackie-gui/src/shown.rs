//! Responsibility: what the windows show, worked out from the bridge's data -- no window behind it.

use std::collections::HashSet;

use mackie_view::{Change, Command, Reading, Snapshot, Strip};

/// The HUD's lines for one change.
#[derive(Debug, Clone, PartialEq)]
pub struct HudText {
    pub place: String,
    pub what: String,
    pub name: String,
    pub reading: String,
    pub unit: String,
    /// The bar under the reading, for a level.
    pub level: Option<f64>,
}

impl HudText {
    pub fn of(change: &Change) -> Self {
        let (place, what) = match change.place.split_once(" · ") {
            Some((place, what)) => (place.to_string(), what.to_string()),
            None => (change.place.clone(), String::new()),
        };
        let (reading, unit, level) = match change.reading {
            Reading::Level(v) => {
                let v = v.clamp(0.0, 1.0);
                (format!("{}", (v * 100.0).round() as i64), "%".to_string(), Some(v))
            }
            Reading::On(on) => ((if on { "ON" } else { "OFF" }).to_string(), String::new(), None),
            Reading::Picked => (String::new(), String::new(), None),
        };
        HudText { place, what, name: change.label.clone(), reading, unit, level }
    }
}

/// Only the last of several moves of one fader or knob: a drag sends dozens, and the gear needs one.
pub fn coalesce(commands: Vec<Command>) -> Vec<Command> {
    let mut seen = HashSet::new();
    let mut kept: Vec<Command> = commands
        .into_iter()
        .rev()
        .filter(|c| match c {
            Command::Fader(n, _) => seen.insert(('f', *n)),
            Command::Knob(n, _) => seen.insert(('k', *n)),
            _ => true,
        })
        .collect();
    kept.reverse();
    kept
}

/// The panel's player row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Player {
    pub name: String,
    pub playing: bool,
    pub rewind: bool,
    pub play: bool,
    pub forward: bool,
    /// The first knob, the one the row shows.
    pub knob: Option<Strip>,
}

impl Player {
    pub fn of(snapshot: &Snapshot) -> Self {
        let bound = |kind: &str| snapshot.transport.iter().any(|t| t == kind);
        Player {
            name: snapshot.player.clone().unwrap_or_default(),
            playing: snapshot.playing.unwrap_or(false),
            rewind: bound("rewind"),
            play: bound("play"),
            forward: bound("forward"),
            knob: snapshot.knobs.first().cloned(),
        }
    }
}
