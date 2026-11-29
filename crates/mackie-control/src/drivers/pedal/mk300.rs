//! Responsibility: drives the M-VAVE MK-300 -- its presets, and the blocks of the loaded one.
//!
//! Targets: `volume` (the preset volume), `knob:B:K` (knob K of block B, B the block id 0..10 of
//! [`BLOCKS`]), `power:B` (block B on/off; reads 1 while it is off, so it is the fader's mute), `none:B`
//! (a block with no level knob: the fader there does nothing).
//!
//! Nobody has measured the knobs' ranges (docs/pedal-banks.md): a fader maps 0..100 onto its travel, and a
//! knob moves one raw unit per detent, whatever the unit is.

use std::collections::BTreeMap;
use std::time::Instant;

use mvave_mk300::catalog;
use mvave_mk300::device::MVave;
use mvave_mk300::mk300::{enabled_offset, knob_offset, Preset, BLOCKS, OFF_VOL};
use mvave_mk300::protocol::SPACE_PRESET;
use pedal_core::midi::Transport;

use super::{level, one, page, stale, to_percent, two, Block, Connect, LiveFader, LiveKnob, Pedal, Result};
use crate::drivers::{unsupported, Driver, Unsupported};

/// The few calls the driver needs from the MK-300.
pub trait Mk300Client: Send {
    /// The 448-byte edit buffer.
    fn preset(&mut self) -> std::result::Result<Vec<u8>, String>;
    fn set_u8(&mut self, offset: usize, v: u8) -> std::result::Result<(), String>;
    fn set_u16(&mut self, offset: usize, v: i64) -> std::result::Result<(), String>;
    fn preset_names(&mut self) -> std::result::Result<Vec<String>, String>;
    fn load_preset(&mut self, index: usize) -> std::result::Result<(), String>;
    fn current(&mut self) -> std::result::Result<usize, String>;
}

impl<T: Transport + Send + 'static> Mk300Client for MVave<T> {
    fn preset(&mut self) -> std::result::Result<Vec<u8>, String> {
        self.read_preset().map(|p| p.raw).map_err(|e| e.to_string())
    }

    fn set_u8(&mut self, offset: usize, v: u8) -> std::result::Result<(), String> {
        MVave::set_u8(self, offset as u32, v, SPACE_PRESET).map_err(|e| e.to_string())
    }

    fn set_u16(&mut self, offset: usize, v: i64) -> std::result::Result<(), String> {
        MVave::set_u16(self, offset as u32, v, SPACE_PRESET).map_err(|e| e.to_string())
    }

    fn preset_names(&mut self) -> std::result::Result<Vec<String>, String> {
        MVave::preset_names(self).map_err(|e| e.to_string())
    }

    fn load_preset(&mut self, index: usize) -> std::result::Result<(), String> {
        MVave::load_preset(self, index as u32).map_err(|e| e.to_string())
    }

    fn current(&mut self) -> std::result::Result<usize, String> {
        self.current_preset_index().map(usize::from).map_err(|e| e.to_string())
    }
}

/// M-VAVE MK-300 over USB SysEx.
///
/// Everything here is read back from the pedal's edit buffer, so a fader on it takes over like any other.
/// The presets (160) are its scenes.
pub struct Mk300 {
    pedal: Pedal<Box<dyn Mk300Client>>,
    /// Reading the 160 names takes a second on the pedal (measured 2026-09-22): read them once, not on
    /// every arrow press.
    names: Option<Vec<String>>,
    /// The edit buffer as last read, and when: every fader and lamp reads it, the pedal is asked once a
    /// second at most.
    preset: Option<Preset>,
    read_at: Option<Instant>,
}

impl Mk300 {
    pub fn new() -> Self {
        Self::with(Box::new(|| {
            MVave::open(None).map(|d| Box::new(d) as Box<dyn Mk300Client>).map_err(|e| e.to_string())
        }))
    }

    pub fn with(connect: Connect<Box<dyn Mk300Client>>) -> Self {
        Mk300 { pedal: Pedal::new("MK-300", connect), names: None, preset: None, read_at: None }
    }

    fn image(&mut self) -> Result<&Preset> {
        if self.preset.is_none() || stale(self.read_at) {
            let raw = self.pedal.with(|c| c.preset())?;
            self.preset = Some(Preset::new(raw).map_err(Unsupported)?);
            self.read_at = Some(Instant::now());
        }
        Ok(self.preset.as_ref().expect("read above"))
    }

    fn put_u16(&mut self, offset: usize, v: i16) -> Result<()> {
        self.pedal.with(|c| c.set_u16(offset, i64::from(v)))?;
        if let Some(p) = &mut self.preset {
            p.raw[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
        }
        Ok(())
    }

    fn knob_name(&mut self, block: usize, knob: usize) -> String {
        let model = self.image().map(|p| p.model(block)).unwrap_or(0);
        let names = catalog::load().model(BLOCKS[block], usize::from(model)).map(|m| m.knobs.clone());
        names.ok().and_then(|n| n.get(knob).cloned()).unwrap_or_else(|| format!("{} {}", BLOCKS[block], knob + 1))
    }

    fn block(&self, preset: &Preset, b: usize) -> Block {
        let cat = catalog::load();
        let model = usize::from(preset.model(b));
        let (label, knobs) = match cat.model(BLOCKS[b], model) {
            Ok(m) => {
                let name = cat.user_import(BLOCKS[b], model).map_or(m.name.clone(), |u| u.name.clone());
                (name, m.knobs.clone())
            }
            Err(_) => (BLOCKS[b].to_string(), Vec::new()),
        };
        let names: Vec<&str> = knobs.iter().map(String::as_str).collect();
        Block {
            target: level(&names).map_or(format!("none:{b}"), |k| format!("knob:{b}:{k}")),
            label,
            power: format!("power:{b}"),
            knobs: knobs
                .iter()
                .enumerate()
                .map(|(k, n)| LiveKnob { target: format!("knob:{b}:{k}"), label: n.clone() })
                .collect(),
        }
    }
}

impl Default for Mk300 {
    fn default() -> Self {
        Self::new()
    }
}

impl Driver for Mk300 {
    fn name(&self) -> &str {
        "mk300"
    }

    /// The blocks of the loaded preset, in signal order.
    fn live_faders(&mut self, which: &str) -> Result<BTreeMap<u32, LiveFader>> {
        let preset = self.image()?.clone();
        let chain = preset.chain();
        let blocks = chain.iter().map(|&b| usize::from(b)).filter(|&b| b < BLOCKS.len());
        let blocks = blocks.map(|b| self.block(&preset, b)).collect();
        page(which, blocks, ("volume", "PRESET VOL"))
    }

    fn read(&mut self, target: &str) -> Result<Option<f64>> {
        if let Some(b) = one(target, "power") {
            return Ok(Some(if self.image()?.enabled(b) { 0.0 } else { 1.0 }));
        }
        if let Some((b, k)) = two(target, "knob") {
            return Ok(Some(f64::from(self.image()?.knob(b, k)) / 100.0));
        }
        if one(target, "none").is_some() {
            return Ok(None);
        }
        Ok(Some(f64::from(self.image()?.volume()) / 100.0))
    }

    fn write(&mut self, target: &str, value: f64) -> Result<()> {
        let v = to_percent(value) as i16;
        if let Some((b, k)) = two(target, "knob") {
            return self.put_u16(knob_offset(b, k), v);
        }
        if let Some(b) = one(target, "none") {
            return unsupported(format!("MK-300: {} has no level knob", BLOCKS[b]));
        }
        self.put_u16(OFF_VOL, v)
    }

    /// One raw unit per detent: nobody knows a knob's range (a delay time is in ms, an EQ band in dB).
    fn nudge(&mut self, target: &str, detents: i32) -> Result<Option<String>> {
        let Some((b, k)) = two(target, "knob") else { return Ok(None) };
        let now = i32::from(self.image()?.knob(b, k));
        let new = (now + detents).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        self.put_u16(knob_offset(b, k), new)?;
        Ok(Some(format!("{} {new}", self.knob_name(b, k))))
    }

    /// The new muted state: true while the block is off.
    fn toggle(&mut self, target: &str) -> Result<bool> {
        let Some(b) = one(target, "power") else { return unsupported(format!("MK-300: toggle {target}")) };
        let on = !self.image()?.enabled(b);
        self.pedal.with(|c| c.set_u8(enabled_offset(b), u8::from(on)))?;
        if let Some(p) = &mut self.preset {
            p.raw[enabled_offset(b)] = u8::from(on);
        }
        Ok(!on)
    }

    fn scenes(&mut self) -> Result<Vec<String>> {
        if self.names.is_none() {
            let names = self.pedal.with(|c| c.preset_names())?;
            self.names = Some(names.iter().map(|n| n.trim().to_string()).collect());
        }
        Ok(self.names.clone().unwrap_or_default())
    }

    fn current_scene(&mut self) -> Result<Option<usize>> {
        self.pedal.with(|c| c.current()).map(Some)
    }

    fn load_scene(&mut self, index: usize) -> Result<()> {
        self.scenes()?;
        self.pedal.with(|c| c.load_preset(index))?;
        self.preset = None; // another preset: read it again
        Ok(())
    }
}
