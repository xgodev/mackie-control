//! Responsibility: the bridge's side of the GUI -- the facts it publishes, the changes it reports and the
//! commands it takes from the panel.

#[allow(unused_imports)]
use super::*;

use crate::view::Facts;
use mackie_view::Command;

impl Bridge {
    /// What the surface did since the last call, oldest first.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// What only the bridge knows, without asking any driver.
    pub fn facts(&self) -> Facts {
        let mut faders = self.faders().clone();
        faders.extend(self.profile.globals.faders.clone());
        Facts {
            bank: self.bank_index,
            faders,
            soloed: self.soloed,
            zeroed: self.value_before.keys().cloned().collect(),
            scene: self.scene_index(),
            visible: self.visible(),
            knobs: self
                .selected_knobs()
                .map(|k| k.iter().cloned().zip(1..).map(|(d, n)| (n, d)).collect())
                .unwrap_or_default(),
        }
    }

    /// Do what the panel asked. A refused write is logged, like one from the surface.
    pub fn apply(&mut self, command: Command) {
        match command {
            // The panel lists only the banks on show, so its i is a position among those.
            Command::Bank(i) => {
                if let Some(&bank) = self.visible().get(i) {
                    self.select_bank(bank);
                }
            }
            Command::Fader(n, value) => {
                let Some(dest) = self.destination(n) else { return };
                // The physical fader no longer matches the value: it has to take over again.
                self.took_over.remove(&(self.bank_index, (n - 1) as u8));
                self.write(&dest, value);
            }
            Command::Mute(n) => self.mute(n),
            Command::Solo(n) => {
                if !self.select_block(n) {
                    self.solo(n)
                }
            }
            Command::Scene(i) => {
                self.load_scene_at(i);
            }
            Command::Transport(kind) => {
                let bound = self.profile.globals.transport(&kind).or_else(|| self.base().transport(&kind)).cloned();
                if let Some(cmd) = bound.or_else(|| self.default_button(&kind)) {
                    self.run_command(&cmd, &kind);
                }
            }
            Command::Switch(i) => self.flip_switch(i),
            Command::Knob(n, value) => {
                if let Some(dest) = self.knob(n) {
                    self.write(&dest, value);
                }
            }
        }
    }

    /// Flip the bank device's own switch number i. A refusal is a log line and nothing else moves.
    fn flip_switch(&mut self, i: usize) {
        let Some(name) = self.device() else { return };
        let Ok(drv) = self.driver(&name) else { return };
        let Some(&(label, target)) = drv.switches().get(i) else { return };
        let flipped = drv.toggle(target);
        match flipped {
            Ok(on) => {
                self.log(&format!("  -> {name} {label}: {}", if on { "on" } else { "off" }));
                let place = self.base().name.to_uppercase();
                self.changes.push(Change { place, label: label.into(), reading: Reading::On(on) });
            }
            Err(e) => self.log(&format!("  !! {name} {label}: {e}")),
        }
    }
}
