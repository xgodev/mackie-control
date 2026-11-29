//! Responsibility: `transport_note` through `tick_flash` of the module that bridges a Mackie surface to its drivers.

#[allow(unused_imports)]
use super::*;

/// The note a transport button kind lights.
pub fn transport_note(kind: &str) -> Option<u8> {
    protocol::note_of(kind).or(match kind {
        "rec" => Some(protocol::REC),
        "solo" => Some(protocol::SOLO),
        "mute" => Some(protocol::MUTE),
        "select" => Some(protocol::SELECT),
        _ => None,
    })
}
impl Flash {
    pub(super) fn led(&self, phase: u32) -> Out {
        protocol::led(self.column_row + self.column, phase.is_multiple_of(2))
    }
}

impl Bridge {
    pub fn new(profile: Profile, factory: Factory, log: Log, state: Option<State>) -> Self {
        let t0 = Instant::now();
        Bridge {
            profile,
            state,
            log,
            factory,
            clock: Box::new(move || t0.elapsed().as_secs_f64()),
            drivers: HashMap::new(),
            out: Vec::new(),
            bank_index: 0,
            soloed: None,
            muted_before: HashMap::new(),
            value_before: HashMap::new(),
            scene_loaded: None,
            scene_of: BTreeMap::new(),
            took_over: HashSet::new(),
            last_seen: HashMap::new(),
            pending: Vec::new(),
            nudges: Vec::new(),
            changes: Vec::new(),
            live: HashMap::new(),
            live_knobs: HashMap::new(),
            selected: HashMap::new(),
            live_due: true,
            live_at: 0.0,
            flash: None,
            absent: HashSet::new(),
        }
    }

    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// What the surface should be sent, oldest first.
    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }

    pub(super) fn send(&mut self, out: Out) {
        self.out.push(out);
    }

    pub(super) fn log(&mut self, line: &str) {
        (self.log)(line);
    }

    // -- drivers -------------------------------------------------------------------------------------

    pub fn driver(&mut self, name: &str) -> drivers::Result<&mut Box<dyn Driver>> {
        if !self.drivers.contains_key(name) {
            let built = (self.factory)(name).map_err(Unsupported)?;
            self.drivers.insert(name.to_string(), built);
        }
        Ok(self.drivers.get_mut(name).expect("just inserted"))
    }

    /// The value as the fader sees it: the destination's range mapped back onto the full travel.
    pub(super) fn read(&mut self, dest: &Destination) -> Option<f64> {
        let raw = self.driver(&dest.driver).and_then(|d| d.read(dest.target())).ok()??;
        let (low, high) = dest.range;
        Some(((raw - low) / (high - low)).clamp(0.0, 1.0))
    }

    pub(super) fn write(&mut self, dest: &Destination, value: f64) -> bool {
        let (low, high) = dest.range;
        match self.driver(&dest.driver).and_then(|d| d.write(dest.target(), low + value * (high - low))) {
            Ok(()) => true,
            Err(e) => {
                self.log(&format!("  !! {}: {e}", dest.label));
                false
            }
        }
    }

    pub(super) fn read_mute(&mut self, dest: &Destination, mute: &str) -> drivers::Result<bool> {
        match self.driver(&dest.driver)?.read(mute)? {
            Some(v) => Ok(v >= 0.5),
            None => Err(Unsupported(format!("{mute} cannot be read"))),
        }
    }

    // -- state ---------------------------------------------------------------------------------------

    /// The bank as the profile writes it, before a live bank's faders are filled in.
    pub fn base(&self) -> &Bank {
        self.profile.bank(self.bank_index as i64)
    }

    /// The faders of the current bank: a live bank's are the ones its driver handed over last.
    pub fn faders(&self) -> &BTreeMap<u32, Destination> {
        if self.base().live.is_some() {
            self.live.get(&self.bank_index).unwrap_or(&NO_FADERS)
        } else {
            &self.base().faders
        }
    }

    /// Ask a live bank's driver which faders it has now. OpenRig's strips change with every project and
    /// chain opened, so they cannot be written in a profile; this runs once a second and right after a bank
    /// change, never on the MIDI thread.
    pub fn refresh_live(&mut self) {
        self.live_due = false;
        let i = self.bank_index;
        let base = self.base().clone();
        let (Some(which), Some(name)) = (base.live.as_deref(), base.driver.as_deref()) else { return };
        let mut knobs: BTreeMap<u32, Vec<Destination>> = BTreeMap::new();
        let faders: BTreeMap<u32, Destination> = match self.driver(name).and_then(|d| d.live_faders(which)) {
            Ok(raw) => raw
                .into_iter()
                .filter(|(n, _)| (1..=8).contains(n))
                .map(|(n, f)| {
                    let label = if f.label.is_empty() { f.target.clone() } else { f.label };
                    if !f.knobs.is_empty() {
                        let turned = f
                            .knobs
                            .into_iter()
                            .map(|k| Destination { label: k.label, ..Destination::new(name, Some(&k.target)) });
                        knobs.insert(n, turned.collect());
                    }
                    let dest =
                        Destination { label, group: f.group, mute: f.mute, ..Destination::new(name, Some(&f.target)) };
                    (n, dest)
                })
                .collect(),
            Err(e) => {
                if self.live.get(&i).is_none_or(|f| !f.is_empty()) {
                    self.log(&format!("  !! {}: {e}", base.name));
                }
                BTreeMap::new()
            }
        };
        if self.selected.get(&i).is_some_and(|n| !knobs.contains_key(n)) {
            self.selected.remove(&i); // the selected block is gone
        }
        let same_knobs = self.live_knobs.get(&i).map_or(knobs.is_empty(), |k| *k == knobs);
        self.live_knobs.insert(i, knobs);
        if self.live.get(&i) == Some(&faders) {
            if !same_knobs && i == self.bank_index {
                self.push_state();
            }
            return;
        }
        let shown: Vec<String> = faders.iter().map(|(n, d)| format!("{n} {}", d.label)).collect();
        let shown = if shown.is_empty() { "no faders".to_string() } else { shown.join(", ") };
        self.live.insert(i, faders);
        self.took_over.retain(|k| k.0 != i);
        self.log(&format!("  .. {}: {shown}", base.name));
        if i == self.bank_index {
            self.push_state();
        }
    }

    /// The block the knobs turn on this bank: the one S picked, else the first block. On a pedal bank the
    /// knobs always belong to the pedal (2026-11-29: "os knobs tem que ser para o pedal corrente").
    pub fn selected_block(&self) -> Option<u32> {
        let knobs = self.live_knobs.get(&self.bank_index)?;
        self.selected.get(&self.bank_index).copied().or_else(|| knobs.keys().next().copied())
    }

    /// The knobs of the block the knobs turn on this bank, if it is a bank of blocks.
    pub fn selected_knobs(&self) -> Option<&Vec<Destination>> {
        let n = self.selected_block()?;
        self.live_knobs.get(&self.bank_index)?.get(&n)
    }

    /// What knob `n` turns: on a bank of blocks, the selected block's parameter -- it wins over a global
    /// knob, or the knob would keep turning Spotify while João edits a pedal (2026-11-28) -- else the global
    /// knob, else the bank's.
    pub fn knob(&self, n: u32) -> Option<Destination> {
        if let Some(knobs) = self.selected_knobs() {
            return knobs.get(n as usize - 1).cloned();
        }
        self.profile.globals.encoders.get(&n).or_else(|| self.base().encoders.get(&n)).cloned()
    }

    /// S on a live fader that carries knobs (a pedal block) selects it for the knobs; S on the selected one
    /// keeps it, since the knobs stay on the pedal. True when it was a block, so S does not solo it as well.
    pub(super) fn select_block(&mut self, fader: u32) -> bool {
        let i = self.bank_index;
        let Some(knobs) = self.live_knobs.get(&i).and_then(|k| k.get(&fader)) else { return false };
        let shown: Vec<&str> = knobs.iter().map(|d| d.label.as_str()).collect();
        let shown = shown.join(", ");
        let label = self.faders().get(&fader).map(|d| d.label.clone()).unwrap_or_default();
        self.selected.insert(i, fader);
        self.log(&format!("  -> knobs on {label}: {shown}"));
        let place = format!("{} · SELECT {fader}", self.base().name);
        self.changes.push(Change { place, label, reading: Reading::On(true) });
        self.push_state();
        true
    }

    /// A global fader wins over the bank's: it is the one that is always there, whichever bank is selected.
    pub fn destination(&self, fader: u32) -> Option<Destination> {
        self.profile.globals.faders.get(&fader).or_else(|| self.faders().get(&fader)).cloned()
    }

    /// BANK ◀▶: the next page of a bank that has more than one, round and round; on a bank of one page,
    /// the next bank.
    pub fn step_page(&mut self, step: i64) {
        let pages = self.profile.pages(self.bank_index);
        if pages.len() < 2 {
            return self.step_bank(step);
        }
        let at = pages.iter().position(|&i| i == self.bank_index).unwrap_or(0) as i64;
        self.select_bank(pages[(at + step).rem_euclid(pages.len() as i64) as usize]);
    }

    /// ▲▼: the next bank, landing on its first page; a bank's further pages are not stops.
    ///
    /// Stop at the ends instead of wrapping: one press too many must not put the rig in a device the user
    /// was walking away from. A bank whose device is unplugged is walked past, as if it were not there.
    pub fn step_bank(&mut self, step: i64) {
        self.bank_index = self.profile.head(self.bank_index);
        let len = self.profile.banks.len() as i64;
        let (mut i, mut left, mut target) = (self.bank_index as i64, step.abs(), self.bank_index);
        while left > 0 {
            i += step.signum();
            if i < 0 || i >= len {
                break;
            }
            if !self.absent.contains(&(i as usize)) && !self.profile.banks[i as usize].continues {
                target = i as usize;
                left -= 1;
            }
        }
        if target != self.bank_index {
            self.select_bank(target);
        }
    }

    /// Banks whose device is off now (see [`absent_banks`]) leave the surface and the panel until it is
    /// back -- only what is on shows (2026-11-28, issue #6). Standing on such a bank moves to the nearest
    /// one still there, the one before it first.
    pub fn set_absent(&mut self, absent: HashSet<usize>) {
        if absent == self.absent {
            return;
        }
        for (i, bank) in self.profile.banks.iter().enumerate() {
            match (self.absent.contains(&i), absent.contains(&i)) {
                (false, true) => (self.log)(&format!("** {}: off, bank hidden", bank.name)),
                (true, false) => (self.log)(&format!("** {}: on, bank back", bank.name)),
                _ => {}
            }
        }
        self.absent = absent;
        if self.absent.contains(&self.bank_index) {
            let len = self.profile.banks.len();
            let before = (0..self.bank_index).rev().find(|i| !self.absent.contains(i));
            if let Some(i) = before.or_else(|| (self.bank_index + 1..len).find(|i| !self.absent.contains(i))) {
                self.select_bank(i);
            }
        } else {
            self.push_state();
        }
    }

    /// The banks on show, as indexes into the profile: what the panel lists and the lamps count. A bank's
    /// further pages are not banks of their own.
    pub fn visible(&self) -> Vec<usize> {
        let banks = &self.profile.banks;
        (0..banks.len()).filter(|&i| !self.absent.contains(&i) && !banks[i].continues).collect()
    }

    // -- scenes --------------------------------------------------------------------------------------

    /// Where the current device is in its scene list. Kept per device: one shared position made the HD 8
    /// think it was on the Ampero's scene 7 (2026-09-22).
    pub fn scene_index(&self) -> Option<usize> {
        self.scene_of.get(&self.profile.head(self.bank_index)).copied().flatten()
    }

    pub(super) fn set_scene_index(&mut self, value: Option<usize>) {
        self.scene_of.insert(self.profile.head(self.bank_index), value);
        self.remember();
    }

    pub(super) fn remember(&self) {
        let Some(state) = &self.state else { return };
        let names: Vec<&str> = self.profile.banks.iter().map(|b| b.name.as_str()).collect();
        let scenes = self.scene_of.iter().filter_map(|(&i, &s)| Some((names.get(i)?.to_string(), s?))).collect();
        state.save(names[self.bank_index], &scenes);
    }

    /// Go back to the device and scene positions of the last run. Loads nothing: it only sets where the
    /// arrows start from.
    pub fn restore(&mut self) {
        let Some(state) = &self.state else { return };
        let data = state.load();
        let names: Vec<String> = self.profile.banks.iter().map(|b| b.name.clone()).collect();
        if let Some(scenes) = data.get("scenes").and_then(|s| s.as_object()) {
            for (name, scene) in scenes {
                if let (Some(i), Some(s)) = (names.iter().position(|n| n == name), scene.as_u64()) {
                    self.scene_of.insert(i, Some(s as usize));
                }
            }
        }
        if let Some(i) = data.get("device").and_then(|d| d.as_str()).and_then(|d| names.iter().position(|n| n == d)) {
            self.bank_index = i;
        }
    }

    /// The driver of this bank's device: its own `driver:`, else the one most of its faders use.
    pub(super) fn device(&self) -> Option<String> {
        self.base().driver.clone().or_else(|| self.bank_driver())
    }

    /// Which scenes this device offers, in order: the profile's list when it has one, otherwise whatever
    /// the device itself reports.
    pub fn scene_names(&mut self) -> Vec<String> {
        if !self.base().scenes.is_empty() {
            return self.base().scenes.clone();
        }
        let Some(name) = self.device() else { return Vec::new() };
        self.driver(&name).and_then(|d| d.scenes()).unwrap_or_default()
    }

    /// Page through the device's scenes, loading each as it is reached -- João asked for it to load on the
    /// press (2026-09-22), the way a pedalboard behaves. The ends hold.
    pub fn step_scene(&mut self, step: i64) {
        let names = self.scene_names();
        if names.is_empty() {
            return;
        }
        if self.scene_index().is_none() {
            let on_device = self.scene_on_device(&names);
            self.set_scene_index(on_device);
        }
        let start = self.scene_index().map_or(0, |s| s as i64 + step);
        let i = start.clamp(0, names.len() as i64 - 1) as usize;
        // At the end of the list the arrow does nothing: reloading the same scene throws away every unsaved
        // tweak on a pedal (2026-09-22).
        if Some(i) == self.scene_index() {
            return;
        }
        if self.load_scene_at(i) {
            self.flash_number(i, protocol::SOLO);
        }
    }

    /// Where the device itself is, as a position in `names` -- or None when it cannot say. A scene picked
    /// on the device must be the starting point of the next arrow, not overwritten by the first scene.
    pub(super) fn scene_on_device(&mut self, names: &[String]) -> Option<usize> {
        let name = self.device()?;
        let drv = self.driver(&name).ok()?;
        let i = drv.current_scene().ok()??;
        let all = drv.scenes().ok()?;
        let scene = all.get(i)?;
        names.iter().position(|n| n == scene)
    }

    pub fn load_scene_at(&mut self, i: usize) -> bool {
        let names = self.scene_names();
        let Some(name) = self.device() else { return false };
        if i >= names.len() {
            return false;
        }
        let loaded = self.driver(&name).and_then(|drv| {
            let all = drv.scenes()?;
            drv.load_scene(all.iter().position(|s| *s == names[i]).unwrap_or(i))
        });
        if let Err(e) = loaded {
            self.log(&format!("  !! scene {}: {e}", names[i]));
            return false;
        }
        self.set_scene_index(Some(i));
        self.changes.push(Change { place: "SCENE".into(), label: names[i].clone(), reading: Reading::Picked });
        self.live_due = true; // a live bank's faders follow its scene
        self.soloed = None;
        self.muted_before.clear();
        self.took_over.clear();
        self.log(&format!("  -> scene {}/{}: {}", i + 1, names.len(), names[i]));
        self.push_state();
        true
    }

    pub fn select_bank(&mut self, i: usize) {
        if i >= self.profile.banks.len() {
            return;
        }
        self.bank_index = i;
        self.live_due = true;
        self.remember();
        self.took_over.clear();
        let pages = self.profile.pages(i);
        let page = if pages.len() > 1 {
            format!(" page {}/{}", pages.iter().position(|&p| p == i).unwrap_or(0) + 1, pages.len())
        } else {
            String::new()
        };
        let line = format!("** bank {}/{}: {}{page}", i + 1, self.profile.banks.len(), self.base().name);
        self.log(&line);
        self.changes.push(Change { place: "BANK".into(), label: self.base().name.clone(), reading: Reading::Picked });
        self.push_state();
        self.flash_bank();
    }

    /// The number shown counts only the banks on show: the first one is always the first lamp.
    pub fn flash_bank(&mut self) {
        let head = self.profile.head(self.bank_index);
        let n = self.visible().iter().position(|&i| i == head).unwrap_or(head);
        self.flash_number(n, protocol::REC);
    }

    /// Show a number as a grid, then get out of the way.
    ///
    /// The lamp under each knob is the **fader-position lamp**: nothing but a pitch bend addresses it, and
    /// it blinks until the physical fader matches (measured 2026-09-22). That is the lamp João reads as the
    /// row, so the row of eight is a pitch bend on that channel; the column is a button lamp -- R for the
    /// device, S for the scene.
    ///
    /// The row is always shown: not showing it was worse than the blink it avoids (2026-09-22, "a luz que
    /// marca a linha NAO esta acendendo"). The flash plays out over [`Bridge::tick`]; a new one finishes
    /// the one still playing first.
    pub fn flash_number(&mut self, n: usize, column_row: u8) {
        self.finish_flash();
        let (row, column) = (n / 8, n % 8);
        if row > 7 {
            return; // beyond 64 there is nothing to show
        }
        let flash = Flash { start: (self.clock)(), row: row as u8, column_row, column: column as u8, sent: 1 };
        self.send(protocol::fader_position(flash.row, 0.0));
        self.send(flash.led(0));
        self.flash = Some(flash);
    }

    /// The whole flash at once, with no waiting between its phases.
    pub fn flash_number_now(&mut self, n: usize, column_row: u8) {
        self.flash_number(n, column_row);
        self.finish_flash();
    }

    /// Send whatever phases of the flash are due by now, and end it when its time is up.
    pub(super) fn tick_flash(&mut self, now: f64) {
        let Some(flash) = &mut self.flash else { return };
        let due = (((now - flash.start) / BLINK).floor().max(0.0) as u32 + 1).min(2 * BLINKS);
        let mut phases = Vec::new();
        while flash.sent < due {
            phases.push(flash.led(flash.sent));
            flash.sent += 1;
        }
        let done = now - flash.start >= 2.0 * f64::from(BLINKS) * BLINK;
        self.out.extend(phases);
        if done {
            self.finish_flash();
        }
    }
}

/// The banks whose device is off: one with a MIDI port ([`drivers::port_hint`]) that is not among `ports`,
/// or one whose driver says it is not there. A bank's device is its `driver:`, else its faders' most common.
pub fn absent_banks(
    profile: &Profile,
    ports: &[String],
    present: &mut dyn FnMut(&str) -> Option<bool>,
) -> HashSet<usize> {
    let mut asked: HashMap<String, bool> = HashMap::new();
    (profile.banks.iter().enumerate())
        .filter(|(_, b)| {
            let Some(name) = b.driver.clone().or_else(|| most_common(b.faders.values().map(|d| d.driver.as_str())))
            else {
                return false;
            };
            if let Some(hint) = drivers::port_hint(&name) {
                return !ports.iter().any(|p| p.contains(hint));
            }
            !*asked.entry(name.clone()).or_insert_with(|| present(&name) != Some(false))
        })
        .map(|(i, _)| i)
        .collect()
}
