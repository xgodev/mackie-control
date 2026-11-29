//! Responsibility: the profile as the editor shows it, and the edits it can make.
//!
//! Only what the editor draws lives here: banks with eight fader slots, the eight knobs and the transport
//! keys that work in every bank. Everything else a profile holds (ranges, takeover, a bank's own scenes)
//! stays in the profile and is kept as it was when the draft is written back.

/// Faders and knobs on the surface, numbered 1 to SLOTS.
pub const SLOTS: usize = 8;
/// The transport keys, in the order the editor lists them.
pub const KEYS: [&str; 5] = ["play", "stop", "forward", "rewind", "record"];

/// One fader or knob. An empty driver is a slot with nothing on it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slot {
    pub label: String,
    pub driver: String,
    pub target: String,
    pub mute: String,
    /// "in" or "out": solo acts only inside a group.
    pub group: String,
}

impl Slot {
    pub fn is_empty(&self) -> bool {
        self.driver.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Label,
    Driver,
    Target,
    Mute,
    Group,
}

impl Field {
    pub fn named(name: &str) -> Option<Field> {
        Some(match name {
            "label" => Field::Label,
            "driver" => Field::Driver,
            "target" => Field::Target,
            "mute" => Field::Mute,
            "group" => Field::Group,
            _ => return None,
        })
    }
}

impl Slot {
    pub fn set(&mut self, field: Field, value: &str) {
        let value = value.trim_start().to_string();
        match field {
            Field::Label => self.label = value,
            Field::Driver => {
                if self.driver.is_empty() && self.group.is_empty() {
                    self.group = "out".into();
                }
                self.driver = value;
            }
            Field::Target => self.target = value,
            Field::Mute => self.mute = value,
            Field::Group => self.group = value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DraftBank {
    pub name: String,
    /// The device the bank is (its scenes, its default faders); empty when the faders say it.
    pub driver: String,
    /// Always SLOTS long.
    pub faders: Vec<Slot>,
    /// The profile bank this one came from, so what the editor does not show is kept; None for a new one.
    pub origin: Option<usize>,
}

impl DraftBank {
    pub fn new(name: &str) -> Self {
        DraftBank { name: name.into(), driver: String::new(), faders: vec![Slot::default(); SLOTS], origin: None }
    }
}

/// A transport key: which driver runs which command on which target.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Key {
    pub kind: String,
    pub driver: String,
    pub target: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Draft {
    pub banks: Vec<DraftBank>,
    /// The knobs of every bank, SLOTS long.
    pub knobs: Vec<Slot>,
    /// One per KEYS entry, in that order.
    pub transport: Vec<Key>,
    /// The drivers a slot can pick.
    pub drivers: Vec<String>,
    /// How each of `drivers` is shown, in the same order.
    pub titles: Vec<String>,
}

impl Draft {
    /// A new bank at the end, with a name no other bank has. Its index.
    pub fn add_bank(&mut self) -> usize {
        let name = (self.banks.len() + 1..)
            .map(|n| format!("BANK {n}"))
            .find(|name| self.banks.iter().all(|b| &b.name != name))
            .unwrap_or_default();
        self.banks.push(DraftBank::new(&name));
        self.banks.len() - 1
    }

    /// Removes a bank, never the last one: a profile with no banks does not load. The index to show next.
    pub fn remove_bank(&mut self, i: usize) -> usize {
        if self.banks.len() > 1 && i < self.banks.len() {
            self.banks.remove(i);
        }
        i.min(self.banks.len() - 1)
    }

    pub fn fader(&mut self, bank: usize, n: usize) -> Option<&mut Slot> {
        self.banks.get_mut(bank)?.faders.get_mut(n)
    }

    pub fn key(&mut self, kind: &str) -> Option<&mut Key> {
        self.transport.iter_mut().find(|k| k.kind == kind)
    }
}
