//! Responsibility: drives the USB pedals.
//! The two USB pedals, through `xgodev/pedal-drivers`. What they have in common: they are often unplugged.
//!
//! A pedal that is not connected must not bring the bridge down, and must be picked up again once it is
//! plugged in -- so the connection is opened on first use, dropped on any failure, and tried again on the
//! next operation.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::{unsupported, LiveFader, LiveKnob, Result, Unsupported};

mod ampero;
mod mk300;

pub use ampero::{Ampero2, AmperoClient};
pub use mk300::{Mk300, Mk300Client};

pub type Connect<C> = Box<dyn FnMut() -> std::result::Result<C, String> + Send>;

pub(crate) struct Pedal<C> {
    label: &'static str,
    connect: Connect<C>,
    client: Option<C>,
}

impl<C> Pedal<C> {
    pub(crate) fn new(label: &'static str, connect: Connect<C>) -> Self {
        Pedal { label, connect, client: None }
    }

    pub(crate) fn with<T>(&mut self, operation: impl FnOnce(&mut C) -> std::result::Result<T, String>) -> Result<T> {
        if self.client.is_none() {
            let c = (self.connect)().map_err(|e| Unsupported(format!("{} is not connected ({e})", self.label)))?;
            self.client = Some(c);
        }
        let result = operation(self.client.as_mut().expect("connected above"));
        result.map_err(|e| {
            self.client = None; // try a fresh connection next time
            Unsupported(format!("{}: {e}", self.label))
        })
    }
}

pub(crate) fn to_percent(value: f64) -> u16 {
    (value.clamp(0.0, 1.0) * 100.0).round() as u16
}

/// A pedal bank's two pages (issue #7): the first eight blocks of the chain, then the rest with the
/// preset volume on fader 8.
pub const PAGE_1: &str = "blocks 1";
pub const PAGE_2: &str = "blocks 2";
const PER_PAGE: usize = 8;

/// How long a read pedal image stands for the pedal: the bridge asks once a second, and every fader and
/// lamp reads it in between.
pub(crate) const FRESH: Duration = Duration::from_secs(1);

pub(crate) fn stale(at: Option<Instant>) -> bool {
    at.is_none_or(|t| t.elapsed() >= FRESH)
}

/// The parameter a block's fader moves: its output level when it has one, else its mix, else none.
pub(crate) fn level(names: &[&str]) -> Option<usize> {
    ["level", "output", "volume", "vol", "mix"]
        .iter()
        .find_map(|want| names.iter().position(|n| n.eq_ignore_ascii_case(want)))
}

/// One block of the chain as a fader: `target` its level (or "" when it has none), `mute` its power, the
/// knobs its parameters.
pub(crate) struct Block {
    pub label: String,
    pub target: String,
    pub power: String,
    pub knobs: Vec<LiveKnob>,
}

/// The faders of page `which`, from the blocks in chain order and the preset volume.
pub(crate) fn page(which: &str, blocks: Vec<Block>, volume: (&str, &str)) -> Result<BTreeMap<u32, LiveFader>> {
    let fader = |b: Block| LiveFader {
        target: b.target,
        label: b.label,
        group: "blocks".into(),
        mute: Some(b.power),
        knobs: b.knobs,
    };
    let mut faders: BTreeMap<u32, LiveFader> = match which {
        PAGE_1 => blocks.into_iter().take(PER_PAGE).map(fader).zip(1..).map(|(f, n)| (n, f)).collect(),
        PAGE_2 => {
            blocks.into_iter().skip(PER_PAGE).take(PER_PAGE - 1).map(fader).zip(1..).map(|(f, n)| (n, f)).collect()
        }
        _ => return unsupported(format!("no page '{which}'")),
    };
    if which == PAGE_2 {
        let (target, label) = volume;
        faders.insert(
            8,
            LiveFader { target: target.into(), label: label.into(), group: "out".into(), ..Default::default() },
        );
    }
    Ok(faders)
}

/// `prefix:a:b` -> (a, b).
pub(crate) fn two(target: &str, prefix: &str) -> Option<(usize, usize)> {
    let mut parts = target.strip_prefix(prefix)?.strip_prefix(':')?.split(':');
    let a = parts.next()?.parse().ok()?;
    let b = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((a, b))
}

/// `prefix:a` -> a.
pub(crate) fn one(target: &str, prefix: &str) -> Option<usize> {
    target.strip_prefix(prefix)?.strip_prefix(':')?.parse().ok()
}
