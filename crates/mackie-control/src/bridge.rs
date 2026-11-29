//! Responsibility: bridges a Mackie surface to its drivers.
//! The bridge: a Mackie surface in, drivers out.
//!
//! Everything the surface cannot know lives here: which fader owns which target (the profile), whether a
//! fader may take over yet (the surface has no motor and never reports its position), what "solo" means on
//! a mixer with no solo bus, and which LEDs to light back.
//!
//! One thread owns a `Bridge` (see `run`): it hands it surface events, calls [`Bridge::tick`] every
//! [`INTERVAL`], and sends whatever [`Bridge::take_out`] returns. Nothing here sleeps.

mod transport_note;
#[allow(unused_imports)]
pub use transport_note::*;
mod finish_flash;
#[allow(unused_imports)]
pub use finish_flash::*;
mod panel;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crate::describe::most_common;
use crate::drivers::{self, Driver, Unsupported};
use crate::profile::{Bank, Command, Destination, Profile};
use crate::protocol::{self, Button, Event, Out};
use crate::state::State;
use mackie_view::{Change, Reading};

/// s: a fader sends ~40 messages/s, so write only the last.
pub const INTERVAL: f64 = 0.03;
/// Takeover tolerance, in 0..1.
pub const NEAR: f64 = 0.02;
/// How much one encoder detent moves a value.
pub const STEP: f64 = 1.0 / 64.0;
/// How many times the bank number blinks after a change.
pub const BLINKS: u32 = 3;
/// s of each on and each off phase.
pub const BLINK: f64 = 0.12;
/// s between asks of "is it playing?" and between refreshes of a live bank.
pub const TRANSPORT_EVERY: f64 = 1.0;

pub type Factory = Box<dyn FnMut(&str) -> Result<Box<dyn Driver>, String> + Send>;
pub type Log = Box<dyn FnMut(&str) + Send>;
pub type Clock = Box<dyn Fn() -> f64 + Send>;

static NO_FADERS: BTreeMap<u32, Destination> = BTreeMap::new();

/// A number shown as a grid, played out as timed steps.
struct Flash {
    start: f64,
    row: u8,
    column_row: u8,
    column: u8,
    /// How many of the blink phases have been sent.
    sent: u32,
}

pub struct Bridge {
    pub profile: Profile,
    pub state: Option<State>,
    log: Log,
    factory: Factory,
    clock: Clock,
    drivers: HashMap<String, Box<dyn Driver>>,
    out: Vec<Out>,
    pub bank_index: usize,
    /// Fader currently soloed, if any.
    pub soloed: Option<u32>,
    /// Mute state before a solo, per fader.
    muted_before: HashMap<u32, bool>,
    /// Value of targets silenced without a mute.
    pub value_before: HashMap<String, f64>,
    /// Fader whose scene was loaded last.
    pub scene_loaded: Option<u32>,
    /// Device (bank) -> position in its scene list.
    scene_of: BTreeMap<usize, Option<usize>>,
    /// (bank, channel) already in control.
    pub took_over: HashSet<(usize, u8)>,
    /// Last position seen per fader.
    pub last_seen: HashMap<(usize, u8), f64>,
    pending: Vec<(u8, f64)>,
    /// Encoder detents waiting for the next drain, with the knob that turned first.
    nudges: Vec<(Destination, u8, i32)>,
    /// What the surface did since the GUI last asked, for its HUD.
    changes: Vec<Change>,
    /// Bank index -> faders a live bank has now.
    live: HashMap<usize, BTreeMap<u32, Destination>>,
    /// Bank index -> fader -> what the knobs turn while S has that fader selected (a pedal block's params).
    live_knobs: HashMap<usize, BTreeMap<u32, Vec<Destination>>>,
    /// Bank index -> the fader whose block S selected.
    selected: HashMap<usize, u32>,
    /// Ask the live bank's driver on the next tick.
    live_due: bool,
    live_at: f64,
    flash: Option<Flash>,
    /// Banks whose device has no MIDI port right now: the arrows walk past them.
    absent: HashSet<usize>,
}
