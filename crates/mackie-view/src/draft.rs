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

/// The players the transport keys can drive, as the editor lists them; "" is none at all.
/// An app's name is what AppleScript calls it; "media" is the media keys, whatever player macOS has.
pub const PLAYERS: [(&str, &str); 4] =
    [("", "None"), ("Spotify", "Spotify"), ("Music", "Apple Music"), ("media", "Any player")];

impl Draft {
    /// Which of PLAYERS the transport drives now; None when it is set by hand to something else.
    pub fn player(&self) -> Option<usize> {
        let bound: Vec<&Key> = self.transport.iter().filter(|k| !k.driver.is_empty()).collect();
        let name = match bound.first() {
            None => "",
            Some(k) if k.driver == "media" => "media",
            Some(k) if k.driver == "app" => k.target.as_str(),
            Some(_) => return None,
        };
        let same = bound.iter().all(|k| k.driver == bound[0].driver && k.target == bound[0].target);
        PLAYERS.iter().position(|(p, _)| *p == name).filter(|_| same)
    }

    /// Points every transport key at one of PLAYERS, and a knob on a player's volume at the new one
    /// (or nowhere, for none or the media keys, which have no volume).
    pub fn set_player(&mut self, i: usize) {
        let Some((name, _)) = PLAYERS.get(i) else { return };
        for k in &mut self.transport {
            let command = match (*name, k.kind.as_str()) {
                ("", _) | (_, "record") | ("media", "stop") => None,
                (_, "play") => Some("playpause"),
                (_, "stop") => Some("pause"),
                (_, "forward") => Some("next track"),
                (_, "rewind") => Some("previous track"),
                _ => None,
            };
            *k = match command {
                Some(c) if *name == "media" => {
                    Key { kind: k.kind.clone(), driver: "media".into(), target: String::new(), command: c.into() }
                }
                Some(c) => {
                    Key { kind: k.kind.clone(), driver: "app".into(), target: name.to_string(), command: c.into() }
                }
                None => Key { kind: k.kind.clone(), ..Key::default() },
            };
        }
        let app = !name.is_empty() && *name != "media";
        for s in self.knobs.iter_mut().filter(|s| s.driver == "app" && PLAYERS.iter().any(|(p, _)| *p == s.target)) {
            if app {
                s.target = name.to_string();
                s.label = PLAYERS[i].1.to_string();
            } else {
                *s = Slot::default();
            }
        }
    }
}
