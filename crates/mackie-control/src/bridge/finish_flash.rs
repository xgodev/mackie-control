//! Responsibility: `finish_flash` through `transport_leds` of the module that bridges a Mackie surface to its drivers.

#[allow(unused_imports)]
use super::*;

impl Bridge {
    /// The blink would otherwise never stop, so the flash ends by handing that channel back the position it
    /// was last seen at -- the surface compares against **where the physical fader is**, and only the
    /// position that fader itself reported settles it (measured 2026-09-22). Until that channel has been
    /// touched there is nothing to send, so the row stays blinking: one touch of that fader stops it.
    /// It is a flash, not a state: `push_state` puts the real LEDs back right after.
    pub(super) fn finish_flash(&mut self) {
        let Some(mut flash) = self.flash.take() else { return };
        while flash.sent < 2 * BLINKS {
            self.out.push(flash.led(flash.sent));
            flash.sent += 1;
        }
        if let Some(&home) = self.last_seen.get(&(self.bank_index, flash.row)) {
            self.send(protocol::fader_position(flash.row, home));
        }
        self.push_state();
    }

    /// Everything the surface can show: fader positions and LEDs.
    pub fn push_state(&mut self) {
        let select_is_bank = self.base().buttons.get("select").map(String::as_str) == Some("bank");
        for fader in 1..=8u32 {
            let ch = (fader - 1) as u8;
            let dest = self.destination(fader);
            // The value is read only when it is going to be sent: a read costs a round trip (117 ms to
            // Spotify through AppleScript, measured 2026-09-22). Only a fader with a destination AND a
            // readable value gets a position: sending one to an unmapped fader makes the surface blink it
            // forever, because nothing will ever align.
            if self.profile.positions {
                if let Some(value) = dest.as_ref().and_then(|d| self.read(d)) {
                    self.send(protocol::fader_position(ch, value));
                }
            }
            let muted = self.is_muted(fader);
            self.send(protocol::led(protocol::MUTE + ch, muted));
            let picked = self.selected_block() == Some(fader);
            self.send(protocol::led(protocol::SOLO + ch, self.soloed == Some(fader) || picked));
            self.send(protocol::led(protocol::REC + ch, self.scene_loaded == Some(fader)));
            // The square button only gets a LED when the profile gave it a job. Banks page with the arrows
            // and there can be any number of them, so eight lamps cannot stand for "the active bank".
            self.send(protocol::led(protocol::SELECT + ch, select_is_bank && self.bank_index == ch as usize));
        }
    }

    /// Light a transport button while its player is there, and leave it dark while the app is closed. Asking
    /// costs a round trip, so the bridge thread leaves this to a thread of its own (see `run`).
    pub fn push_transport(&mut self) {
        let leds = transport_leds(&self.profile, self.bank_index, &mut self.drivers, &mut self.factory);
        self.out.extend(leds);
    }

    pub(super) fn is_muted(&mut self, fader: u32) -> bool {
        let Some(dest) = self.destination(fader) else { return false };
        match dest.mute.clone() {
            None => self.value_before.contains_key(dest.target()),
            Some(mute) => self.read_mute(&dest, &mute).unwrap_or(false),
        }
    }

    // -- faders --------------------------------------------------------------------------------------

    pub fn fader(&mut self, channel: u8, value: f64) {
        let Some(dest) = self.destination(u32::from(channel) + 1) else { return };
        let key = (self.bank_index, channel);
        if !dest.takeover {
            self.took_over.insert(key);
        }
        if !self.took_over.contains(&key) {
            let current = self.read(&dest);
            let previous = self.last_seen.get(&key).copied();
            // Gear that cannot answer (OpenRig closed) cannot hold the fader.
            let crossed = matches!((current, previous), (Some(c), Some(p)) if (p - c) * (value - c) < 0.0);
            match current {
                Some(c) if (value - c).abs() > NEAR && !crossed => {
                    if previous.is_none() {
                        self.log(&format!(
                            "  .. fader {} ({}) is held: move it to {c:.2} to take over (now at {value:.2})",
                            channel + 1,
                            dest.label
                        ));
                    }
                    self.last_seen.insert(key, value);
                    return;
                }
                _ => {
                    self.took_over.insert(key);
                    self.log(&format!("  .. fader {} ({}) took over", channel + 1, dest.label));
                }
            }
        }
        self.last_seen.insert(key, value);
        match self.pending.iter_mut().find(|(c, _)| *c == channel) {
            Some(p) => p.1 = value,
            None => self.pending.push((channel, value)),
        }
    }

    // -- encoders ------------------------------------------------------------------------------------

    /// An endless knob nudges its destination: no position, no takeover.
    ///
    /// The detents are only added up here. Applying one costs a read and a write, and a write can take a
    /// tenth of a second -- 117 ms to Spotify through AppleScript, measured 2026-09-22 -- so the drain
    /// applies the sum, once.
    pub fn encoder(&mut self, channel: u8, delta: i32) {
        let Some(dest) = self.knob(u32::from(channel) + 1) else { return };
        match self.nudges.iter_mut().find(|(d, _, _)| *d == dest) {
            Some(n) => n.2 += delta,
            None => self.nudges.push((dest, channel, delta)),
        }
    }

    pub(super) fn apply_nudge(&mut self, dest: &Destination, channel: u8, delta: i32) {
        let place = format!("KNOB {}", channel + 1);
        match self.driver(&dest.driver).and_then(|d| d.nudge(dest.target(), delta)) {
            Ok(None) => {}
            Ok(Some(shown)) => {
                self.log(&format!("  .. {shown}"));
                self.changes.push(Change { place, label: shown, reading: Reading::Picked });
                return;
            }
            Err(e) => {
                self.log(&format!("  !! {}: {e}", dest.label));
                return;
            }
        }
        let Some(current) = self.read(dest) else {
            self.log(&format!("  !! {}: cannot be read, so it cannot be nudged", dest.label));
            return;
        };
        let new = (current + f64::from(delta) * STEP).clamp(0.0, 1.0);
        if self.write(dest, new) {
            self.log(&format!("  .. {} {new:.2}", dest.label));
            self.changes.push(Change { place, label: dest.label.clone(), reading: Reading::Level(new) });
        }
    }

    /// Apply the last position of each fader and the summed encoder detents.
    pub fn drain(&mut self) {
        for (dest, channel, delta) in std::mem::take(&mut self.nudges) {
            if delta != 0 {
                self.apply_nudge(&dest, channel, delta);
            }
        }
        for (channel, value) in std::mem::take(&mut self.pending) {
            if let Some(dest) = self.destination(u32::from(channel) + 1) {
                if self.write(&dest, value) {
                    let place = format!("{} · FADER {}", self.base().name, channel + 1);
                    self.changes.push(Change { place, label: dest.label.clone(), reading: Reading::Level(value) });
                    if self.profile.positions {
                        self.send(protocol::fader_position(channel, value)); // aligns the LED
                    }
                }
            }
        }
    }

    /// Everything that is due: the drain, a live bank's faders (right after a change, then once a second),
    /// and the phases of a flash.
    pub fn tick(&mut self) {
        let now = (self.clock)();
        self.drain();
        if self.live_due || now - self.live_at >= TRANSPORT_EVERY {
            self.live_at = now;
            self.refresh_live();
        }
        self.tick_flash(now);
    }

    // -- buttons -------------------------------------------------------------------------------------

    pub fn mute(&mut self, fader: u32) {
        let Some(dest) = self.destination(fader) else { return };
        let (low, high) = dest.range;
        let target = dest.target().to_string();
        let result = if let Some(mute) = &dest.mute {
            self.driver(&dest.driver).and_then(|d| d.toggle(mute))
        } else if let Some(before) = self.value_before.remove(&target) {
            // No mute: hand it back.
            self.driver(&dest.driver).and_then(|d| d.write(&target, low + before * (high - low))).map(|()| false)
        } else {
            // No mute: zero it.
            let before = self.read(&dest).unwrap_or(0.0);
            self.value_before.insert(target.clone(), before);
            self.driver(&dest.driver).and_then(|d| d.write(&target, 0.0)).map(|()| true)
        };
        match result {
            Ok(on) => {
                let place = format!("{} · MUTE {fader}", self.base().name);
                self.changes.push(Change { place, label: dest.label.clone(), reading: Reading::On(on) });
            }
            Err(e) => self.log(&format!("  !! mute {}: {e}", dest.label)),
        }
        self.push_state();
    }

    /// Only this fader's destination plays -- within its own group.
    pub fn solo(&mut self, fader: u32) {
        let Some(chosen) = self.destination(fader) else { return };
        let mut all = self.faders().clone();
        all.extend(self.profile.globals.faders.clone());
        let peers: Vec<(u32, Destination)> = all.into_iter().filter(|(_, d)| d.group == chosen.group).collect();
        if self.soloed == Some(fader) {
            for (n, dest) in &peers {
                if dest.mute.is_some() {
                    let was = self.muted_before.get(n).copied().unwrap_or(false);
                    self.set_mute(dest, was);
                } else if let Some(before) = self.value_before.remove(dest.target()) {
                    self.write(dest, before);
                }
            }
            self.soloed = None;
            self.muted_before.clear();
            self.log("  -> solo off");
        } else {
            if self.soloed.is_none() {
                self.muted_before = peers.iter().map(|(n, _)| (*n, self.is_muted(*n))).collect();
            }
            for (n, dest) in &peers {
                let silence = *n != fader;
                if dest.mute.is_some() {
                    self.set_mute(dest, silence);
                } else if silence {
                    if !self.value_before.contains_key(dest.target()) {
                        let before = self.read(dest).unwrap_or(0.0);
                        self.value_before.insert(dest.target().to_string(), before);
                    }
                    self.write(dest, 0.0);
                } else if let Some(before) = self.value_before.remove(dest.target()) {
                    self.write(dest, before);
                }
            }
            self.soloed = Some(fader);
            self.log(&format!("  -> solo on {}", chosen.label));
        }
        let place = format!("{} · SOLO {fader}", self.base().name);
        self.changes.push(Change { place, label: chosen.label.clone(), reading: Reading::On(self.soloed.is_some()) });
        self.push_state();
    }

    /// One refused write must not abort the rest of a solo.
    pub(super) fn set_mute(&mut self, dest: &Destination, muted: bool) {
        let mute = dest.mute.clone().unwrap_or_default();
        let result = self.read_mute(dest, &mute).and_then(|now| {
            if now != muted {
                self.driver(&dest.driver)?.toggle(&mute)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            self.log(&format!("  !! mute {}: {e}", dest.label));
        }
    }

    /// R n loads the n-th scene **of the same list the arrows page** -- the profile's when it has one. They
    /// used to disagree: R went by the device's own order and the arrows by the profile's.
    pub fn scene(&mut self, fader: u32) {
        if self.load_scene_at(fader as usize - 1) {
            self.scene_loaded = Some(fader);
            self.flash_number(fader as usize - 1, protocol::SOLO);
        }
    }

    // -- input ---------------------------------------------------------------------------------------

    pub fn on_midi(&mut self, msg: &[u8]) {
        match protocol::decode(msg) {
            Some(Event::Fader { channel, value }) => self.fader(channel, value),
            Some(Event::Encoder { channel, delta }) => self.encoder(channel, delta),
            Some(Event::Button(b)) if b.pressed => self.button(b),
            _ => {}
        }
    }

    /// The driver a bank's own buttons belong to: the one most of its faders use. With a single driver per
    /// bank (the usual case) this is just that driver.
    pub fn bank_driver(&self) -> Option<String> {
        most_common(self.faders().values().map(|d| d.driver.as_str()))
    }

    /// What the bank's driver says this button does, if the profile did not say.
    pub fn default_button(&mut self, kind: &str) -> Option<Command> {
        let name = self.bank_driver()?;
        let drv = self.driver(&name).ok()?;
        let command = drv.buttons().iter().find(|(k, _)| *k == kind)?.1;
        let target = self.faders().values().find(|d| d.driver == name).and_then(|d| d.target.clone());
        Some(Command { driver: name, target, command: command.into() })
    }

    pub fn button(&mut self, b: Button) {
        let kind = b.kind();
        let channel = u32::from(b.channel().unwrap_or(0));
        let actions = self.base().buttons.clone();
        match kind {
            "arrow_right" => self.step_scene(1),
            "arrow_left" => self.step_scene(-1),
            "bank_right" => self.step_page(1),
            "bank_left" => self.step_page(-1),
            "arrow_down" => self.step_bank(1),
            "arrow_up" => self.step_bank(-1),
            "mute" => self.mute(channel + 1),
            "solo" => {
                if !self.select_block(channel + 1) {
                    self.solo(channel + 1)
                }
            }
            "rec"
                if actions.get("rec").map(String::as_str) == Some("scene")
                    || (!actions.contains_key("rec")
                        && self.default_button("rec").is_some_and(|c| c.command == "scene")) =>
            {
                self.scene(channel + 1)
            }
            "select" if actions.get("select").map(String::as_str) == Some("bank") => self.select_bank(channel as usize),
            _ => {
                let bound = self.profile.globals.transport(kind).or_else(|| self.base().transport(kind)).cloned();
                if let Some(mut cmd) = bound.or_else(|| self.default_button(kind)) {
                    // A per-button command ("scene {n}") names the button it came from, 1-based.
                    let numbered = cmd.command.contains("{n}");
                    cmd.command = cmd.command.replace("{n}", &(channel + 1).to_string());
                    if self.run_command(&cmd, kind) && numbered && kind == "rec" {
                        self.scene_loaded = Some(channel + 1);
                        self.live_due = true; // a scene changes the values the faders show
                        self.push_state();
                    }
                }
            }
        }
    }

    /// True when the driver ran it.
    pub fn run_command(&mut self, cmd: &Command, label: &str) -> bool {
        let target = cmd.target.clone().unwrap_or_default();
        match self.driver(&cmd.driver).and_then(|d| d.command(&target, &cmd.command)) {
            Ok(()) => {
                self.log(&format!("  -> {label}: {}", cmd.command));
                true
            }
            Err(e) => {
                self.log(&format!("  !! {label}: {e}"));
                false
            }
        }
    }
}

/// The transport lamps of a bank: lit while the app is there at all (a bound button that does nothing
/// because the app is closed should not look available). One ask per player, not per button: four buttons
/// bound to Spotify meant four round trips a second (2026-09-22).
pub fn transport_leds(
    profile: &Profile,
    bank_index: usize,
    drivers: &mut HashMap<String, Box<dyn Driver>>,
    factory: &mut Factory,
) -> Vec<Out> {
    let mut bound: Vec<(String, Command)> = profile.bank(bank_index as i64).transport.clone();
    for (kind, cmd) in &profile.globals.transport {
        match bound.iter_mut().find(|(k, _)| k == kind) {
            Some(b) => b.1 = cmd.clone(),
            None => bound.push((kind.clone(), cmd.clone())),
        }
    }
    // (driver, target) -> what it answered.
    type Player = (String, Option<String>);
    let mut known: Vec<(Player, Option<bool>)> = Vec::new();
    let mut leds = Vec::new();
    for (kind, cmd) in bound {
        let Some(note) = transport_note(&kind) else { continue };
        let key = (cmd.driver.clone(), cmd.target.clone());
        let playing = match known.iter().find(|(k, _)| *k == key) {
            Some((_, p)) => *p,
            None => {
                let target = cmd.target.clone().unwrap_or_default();
                if !drivers.contains_key(&cmd.driver) {
                    if let Ok(d) = factory(&cmd.driver) {
                        drivers.insert(cmd.driver.clone(), d);
                    }
                }
                let p = drivers.get_mut(&cmd.driver).and_then(|d| d.playing(&target).ok()).flatten();
                known.push((key, p));
                p
            }
        };
        leds.push(protocol::led(note, playing.is_some()));
    }
    leds
}
