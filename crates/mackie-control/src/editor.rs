//! Responsibility: the profile editor's side of the profile -- a draft out of it, the draft back into it,
//! and the YAML written to disk.
//!
//! The editor works on the profile as written, not as expanded: a bank that is a device's default banks
//! (`{driver: openrig}`) stays one line. What the draft does not show (ranges, takeover, a bank's scenes
//! and buttons) is carried over from the profile it came from.

use std::collections::BTreeMap;
use std::path::Path;

use mackie_view::draft::{Draft, DraftBank, Key, Slot, KEYS, SLOTS};

use crate::drivers::{default_banks, KNOWN};
use crate::profile::{expand_user, parse_str, Bank, Command, Destination, Profile};

/// How the editor names a driver.
pub fn title(driver: &str) -> &str {
    match driver {
        "hd8" => "Quantum HD 8",
        "mac" => "Mac volume",
        "app" => "App on the Mac",
        "media" => "Media keys",
        "mk300" => "M-VAVE MK-300",
        "ampero2" => "Hotone Ampero II",
        "openrig" => "JoVee",
        other => other,
    }
}

/// The name a profile gets for a bank that writes none.
fn unnamed(i: usize) -> String {
    format!("bank {}", i + 1)
}

/// The name the bridge shows for a bank: a nameless device bank takes its device's own.
fn shown_name(i: usize, bank: &Bank) -> String {
    if bank.name != unnamed(i) || !bank.faders.is_empty() {
        return bank.name.clone();
    }
    let own: Vec<_> = bank.driver.as_deref().map(default_banks).unwrap_or_default();
    // One bank, or one bank's pages (the same name on each): that name.
    match own.first() {
        Some(first) if !first.name.is_empty() && own.iter().all(|b| b.name == first.name) => first.name.clone(),
        _ => bank.name.clone(),
    }
}

fn slot(dest: Option<&Destination>) -> Slot {
    let Some(d) = dest else { return Slot::default() };
    Slot {
        label: d.label.clone(),
        driver: d.driver.clone(),
        target: d.target().to_string(),
        mute: d.mute.clone().unwrap_or_default(),
        group: d.group.clone(),
    }
}

fn slots(of: &BTreeMap<u32, Destination>) -> Vec<Slot> {
    (1..=SLOTS as u32).map(|n| slot(of.get(&n))).collect()
}

/// What the editor shows of a profile as written.
pub fn draft(profile: &Profile) -> Draft {
    Draft {
        banks: profile
            .banks
            .iter()
            .enumerate()
            .map(|(i, b)| DraftBank {
                name: shown_name(i, b),
                driver: b.driver.clone().unwrap_or_default(),
                faders: slots(&b.faders),
                origin: Some(i),
            })
            .collect(),
        knobs: slots(&profile.globals.encoders),
        transport: KEYS
            .iter()
            .map(|kind| match profile.globals.transport(kind) {
                Some(c) => Key {
                    kind: kind.to_string(),
                    driver: c.driver.clone(),
                    target: c.target.clone().unwrap_or_default(),
                    command: c.command.clone(),
                },
                None => Key { kind: kind.to_string(), ..Key::default() },
            })
            .collect(),
        drivers: KNOWN.iter().map(|d| d.to_string()).collect(),
        titles: KNOWN.iter().map(|d| title(d).to_string()).collect(),
    }
}

fn text(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// The slots back as destinations, each keeping what the editor does not show from the one it replaces.
fn destinations(slots: &[Slot], before: &BTreeMap<u32, Destination>) -> BTreeMap<u32, Destination> {
    slots
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.driver.trim().is_empty())
        .map(|(i, s)| {
            let n = i as u32 + 1;
            let mut d = before.get(&n).cloned().unwrap_or_else(|| Destination::new(s.driver.trim(), None));
            d.driver = s.driver.trim().to_string();
            d.target = text(&s.target);
            d.label = text(&s.label).or_else(|| d.target.clone()).unwrap_or_default();
            d.group = text(&s.group).unwrap_or_else(|| "out".into());
            d.mute = text(&s.mute);
            (n, d)
        })
        .collect()
}

/// The profile with the draft's edits in it.
pub fn apply(draft: &Draft, profile: &Profile) -> Profile {
    let banks = draft
        .banks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let before = b.origin.and_then(|o| profile.banks.get(o)).cloned().unwrap_or_default();
            let kept_name = b.origin.and_then(|o| Some((o, profile.banks.get(o)?)));
            let name = match kept_name {
                // A nameless device bank stays nameless while its shown name is untouched.
                Some((o, was)) if b.name == shown_name(o, was) && was.name == unnamed(o) => unnamed(i),
                _ => b.name.trim().to_string(),
            };
            Bank { name, driver: text(&b.driver), faders: destinations(&b.faders, &before.faders), ..before }
        })
        .collect();
    let mut globals = profile.globals.clone();
    globals.encoders = destinations(&draft.knobs, &profile.globals.encoders);
    let bound: Vec<(String, Command)> = draft
        .transport
        .iter()
        .filter_map(|k| {
            let command = Command { driver: text(&k.driver)?, target: text(&k.target), command: text(&k.command)? };
            Some((k.kind.clone(), command))
        })
        .collect();
    // The profile's order first, so an untouched profile writes back the same.
    let mut transport: Vec<(String, Command)> =
        profile.globals.transport.iter().filter_map(|(k, _)| bound.iter().find(|(b, _)| b == k).cloned()).collect();
    for b in bound {
        if !transport.iter().any(|(k, _)| *k == b.0) {
            transport.push(b);
        }
    }
    globals.transport = transport;
    Profile { banks, globals, ..profile.clone() }
}

/// A scalar as YAML reads it back: plain when it is plain words, quoted otherwise.
fn scalar(s: &str) -> String {
    let plain = s.chars().next().is_some_and(char::is_alphanumeric)
        && !s.ends_with(' ')
        && s.chars().all(|c| c.is_alphanumeric() || " _./+-()".contains(c))
        && !matches!(s.to_lowercase().as_str(), "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "y" | "n")
        && s.parse::<f64>().is_err();
    if plain {
        s.to_string()
    } else {
        serde_json::to_string(s).unwrap_or_default()
    }
}

fn flow(pairs: &[(&str, String)]) -> String {
    let inner: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!("{{{}}}", inner.join(", "))
}

fn destination(d: &Destination) -> String {
    let mut pairs = vec![("driver", scalar(&d.driver))];
    if let Some(t) = &d.target {
        pairs.push(("target", scalar(t)));
    }
    if d.label != d.target() || d.target.is_none() && !d.label.is_empty() {
        pairs.push(("label", scalar(&d.label)));
    }
    pairs.push(("group", scalar(&d.group)));
    if let Some(m) = &d.mute {
        pairs.push(("mute", scalar(m)));
    }
    if !d.takeover {
        pairs.push(("takeover", "false".into()));
    }
    if d.range != (0.0, 1.0) {
        pairs.push(("range", format!("[{:?}, {:?}]", d.range.0, d.range.1)));
    }
    flow(&pairs)
}

fn command(c: &Command) -> String {
    let mut pairs = vec![("driver", scalar(&c.driver))];
    if let Some(t) = &c.target {
        pairs.push(("target", scalar(t)));
    }
    pairs.push(("command", scalar(&c.command)));
    flow(&pairs)
}

fn block(out: &mut String, indent: &str, bank: &Bank) {
    let mut rows = |key: &str, items: Vec<(String, String)>| {
        if items.is_empty() {
            return;
        }
        out.push_str(&format!("{indent}{key}:\n"));
        for (k, v) in items {
            out.push_str(&format!("{indent}  {k}: {v}\n"));
        }
    };
    rows("faders", bank.faders.iter().map(|(n, d)| (n.to_string(), destination(d))).collect());
    rows("encoders", bank.encoders.iter().map(|(n, d)| (n.to_string(), destination(d))).collect());
    rows("buttons", bank.buttons.iter().map(|(k, v)| (scalar(k), scalar(v))).collect());
    rows("transport", bank.transport.iter().map(|(k, c)| (scalar(k), command(c))).collect());
}

/// The profile as YAML that [`parse_str`] reads back to the same profile.
pub fn to_yaml(profile: &Profile) -> String {
    let mut out = String::from("# Written by the mackie-control profile editor.\n");
    if profile.surface != crate::surfaces::DEFAULT {
        out.push_str(&format!("surface: {}\n", scalar(&profile.surface)));
    }
    if profile.positions {
        out.push_str("positions: true\n");
    }
    let g = &profile.globals;
    if !(g.faders.is_empty() && g.encoders.is_empty() && g.buttons.is_empty() && g.transport.is_empty()) {
        out.push_str("\nglobal:\n");
        block(&mut out, "  ", g);
    }
    out.push_str("\nbanks:\n");
    for (i, b) in profile.banks.iter().enumerate() {
        let mut head = Vec::new();
        if b.name != unnamed(i) {
            head.push(format!("name: {}", scalar(&b.name)));
        }
        if let Some(d) = &b.driver {
            head.push(format!("driver: {}", scalar(d)));
        }
        if !b.scenes.is_empty() {
            let scenes: Vec<String> = b.scenes.iter().map(|s| scalar(s)).collect();
            head.push(format!("scenes: [{}]", scenes.join(", ")));
        }
        if let Some(d) = &b.default {
            head.push(format!("default: {}", scalar(d)));
        }
        if let Some(l) = &b.live {
            head.push(format!("live: {}", scalar(l)));
        }
        let mut body = String::new();
        block(&mut body, "    ", b);
        if head.is_empty() {
            head.push(format!("name: {}", scalar(&b.name)));
        }
        if body.is_empty() {
            out.push_str(&format!("  - {{{}}}\n", head.join(", ")));
        } else {
            out.push_str(&format!("  - {}\n", head[0]));
            for h in &head[1..] {
                out.push_str(&format!("    {h}\n"));
            }
            out.push_str(&body);
        }
    }
    out
}

/// Writes the draft into the profile file. The first save keeps the hand-written file next to it as
/// `.bak`, comments and all, since the editor writes none back.
pub fn save(path: &str, draft: &Draft) -> Result<(), String> {
    let path = expand_user(path);
    let was = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let profile = parse_str(&was)?;
    let yaml = to_yaml(&apply(draft, &profile));
    parse_str(&yaml).map_err(|e| format!("the edited profile does not load: {e}"))?;
    let backup = backup_of(&path);
    if !backup.exists() {
        std::fs::write(&backup, &was).map_err(|e| format!("{}: {e}", backup.display()))?;
    }
    std::fs::write(&path, yaml).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn backup_of(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".bak");
    path.with_file_name(name)
}
