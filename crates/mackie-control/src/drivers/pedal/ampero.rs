//! Responsibility: drives the Hotone Ampero II Stage -- its patches, their five scenes, and the blocks of
//! the loaded patch.
//!
//! Targets: `volume` (the patch volume), `slot:S:P` (parameter P of the block in slot S, 0..11), `power:S`
//! (that block on/off in the current scene; reads 1 while it is off, so it is the fader's mute), `none:S`
//! (a block with no parameters). Values are the pedal's display units (a delay Time of 500 is 500 ms), and
//! the catalog's DisplayMin..DisplayMax maps onto the fader's travel.
//!
//! **Edits work on scene 1 only.** On scenes 2-5 firmware V1.7.0 halts ("SceneNum == SCENE_1,
//! PresetInterface.c:2279", pedal-drivers `SCENE1_ONLY`), so every write asks the pedal for its scene first
//! and is refused off scene 1.

use std::collections::BTreeMap;
use std::time::Instant;

use hotone_ampero2::catalog::{self, Param};
use hotone_ampero2::device::Ampero;
use hotone_ampero2::patch::{self, PatchImage};
use hotone_ampero2::protocol::{self as amp, SLOTS};
use pedal_core::midi::Transport;

use super::{level, one, page, stale, to_percent, two, Block, Connect, LiveFader, LiveKnob, Pedal, Result};
use crate::drivers::{unsupported, Driver, Unsupported};

/// `order[position] = slot`, the 12 slots in screen order (pedal-drivers docs/protocol.md, 2026-09-22).
const ORDER: usize = 176;
/// Parameter P of slot S in scene C is the f32 at PARAMS + 1200 C + 100 S + 4 P.
const PARAMS: usize = 256;
const SCENES: usize = 5;

pub trait AmperoClient: Send {
    fn set_volume(&mut self, v: u16) -> std::result::Result<(), String>;
    fn patch_names(&mut self) -> std::result::Result<Vec<String>, String>;
    fn load_patch(&mut self, index: usize) -> std::result::Result<(), String>;
    fn current(&mut self) -> std::result::Result<usize, String>;
    /// The image of patch `index`; for the loaded one it is the edit buffer.
    fn patch(&mut self, index: usize) -> std::result::Result<Vec<u8>, String>;
    /// The scene on now, 0-based.
    fn scene(&mut self) -> std::result::Result<usize, String>;
    fn set_scene(&mut self, scene: usize) -> std::result::Result<(), String>;
    fn set_param(&mut self, slot: usize, index: usize, value: f32) -> std::result::Result<(), String>;
    /// One power byte per slot for `scene`.
    fn set_powers(&mut self, scene: usize, powers: &[u8]) -> std::result::Result<(), String>;
}

impl<T: Transport + Send + 'static> AmperoClient for Ampero<T> {
    fn set_volume(&mut self, v: u16) -> std::result::Result<(), String> {
        self.send(&amp::msg_set_patch_volume(v)).map_err(|e| e.to_string())
    }

    fn patch_names(&mut self) -> std::result::Result<Vec<String>, String> {
        let query = amp::msg_query_inventory("patches").map_err(|e| e.to_string())?;
        let dump = self.request_dump(&query).map_err(|e| e.to_string())?;
        Ok(patch::patch_names(&patch::decode_reply(&dump).map_err(|e| e.to_string())?))
    }

    fn load_patch(&mut self, index: usize) -> std::result::Result<(), String> {
        self.send(&amp::msg_load_patch(index as u32)).map_err(|e| e.to_string())
    }

    fn current(&mut self) -> std::result::Result<usize, String> {
        self.current_patch().map(|i| i as usize).map_err(|e| e.to_string())
    }

    fn patch(&mut self, index: usize) -> std::result::Result<Vec<u8>, String> {
        self.get_patch(index as u32).map(|p| p.raw).map_err(|e| e.to_string())
    }

    fn scene(&mut self) -> std::result::Result<usize, String> {
        let reply = self.request(&amp::msg_query_scene()).map_err(|e| e.to_string())?;
        reply.payload.get(amp::SCENE_REPLY_INDEX).map(|&s| usize::from(s)).ok_or_else(|| "short scene reply".into())
    }

    fn set_scene(&mut self, scene: usize) -> std::result::Result<(), String> {
        self.send(&amp::msg_scene(scene as u8)).map_err(|e| e.to_string())
    }

    fn set_param(&mut self, slot: usize, index: usize, value: f32) -> std::result::Result<(), String> {
        self.send(&amp::msg_set_param(slot as u8, index as u8, value)).map_err(|e| e.to_string())
    }

    fn set_powers(&mut self, scene: usize, powers: &[u8]) -> std::result::Result<(), String> {
        let msg = amp::msg_scene_powers(scene as u8, powers).map_err(|e| e.to_string())?;
        self.send(&msg).map_err(|e| e.to_string())
    }
}

/// Hotone Ampero II Stage over USB SysEx.
///
/// The patch volume can be written but not read -- the protocol has no query for it. So reading `volume`
/// answers None until the driver has written a value (the bridge then applies a fader at once instead of
/// waiting for takeover), and forgets it when a patch loads, because the volume belongs to the patch. The
/// patches (300) are its scenes; the patch's own five scenes are R1-R5.
pub struct Ampero2 {
    pedal: Pedal<Box<dyn AmperoClient>>,
    written: Option<f64>,
    /// 300 names: ask once, not per press.
    names: Option<Vec<String>>,
    /// The loaded patch's index and image, read again only when another patch is loaded.
    image: Option<(usize, PatchImage)>,
    /// The scene on now (0-based), as last asked.
    scene: usize,
    read_at: Option<Instant>,
}

impl Ampero2 {
    pub fn new() -> Self {
        Self::with(Box::new(|| {
            Ampero::open(None).map(|d| Box::new(d) as Box<dyn AmperoClient>).map_err(|e| e.to_string())
        }))
    }

    pub fn with(connect: Connect<Box<dyn AmperoClient>>) -> Self {
        Ampero2 {
            pedal: Pedal::new("Ampero II", connect),
            written: None,
            names: None,
            image: None,
            scene: 0,
            read_at: None,
        }
    }

    /// Which patch and scene are on, at most once a second; the image only when the patch changed.
    fn image(&mut self) -> Result<&PatchImage> {
        if self.image.is_none() || stale(self.read_at) {
            let current = self.pedal.with(|c| c.current())?;
            self.scene = self.pedal.with(|c| c.scene())?.min(SCENES - 1);
            if self.image.as_ref().is_none_or(|(i, _)| *i != current) {
                let raw = self.pedal.with(|c| c.patch(current))?;
                let img = patch::parse_image(&raw).map_err(|e| Unsupported(format!("Ampero II: {e}")))?;
                self.image = Some((current, img));
                self.written = None;
            }
            self.read_at = Some(Instant::now());
        }
        Ok(&self.image.as_ref().expect("read above").1)
    }

    /// Asked of the pedal before every edit, never from the cache: a scene picked on the pedal a moment
    /// ago must not let a write through.
    fn on_scene_1(&mut self) -> Result<()> {
        let scene = self.pedal.with(|c| c.scene())?;
        self.scene = scene.min(SCENES - 1);
        if scene != 0 {
            return unsupported(format!(
                "Ampero II: edits work on scene 1 only (scene {} is on; the firmware halts on scenes 2-5)",
                scene + 1
            ));
        }
        Ok(())
    }

    /// Parameter `index` of `slot` in the scene on now, in display units.
    fn value(&mut self, slot: usize, index: usize) -> Result<f64> {
        self.image()?;
        let img = &self.image.as_ref().expect("read above").1;
        Ok(f64::from(img.param(self.scene, slot, index)))
    }

    fn param(&mut self, slot: usize, index: usize) -> Result<Option<Param>> {
        let code = self.image()?.slot_codes.get(slot).copied().flatten();
        let model = code.and_then(|c| catalog::load().by_code(c));
        Ok(model.and_then(|m| m.params.iter().find(|p| p.index as usize == index).cloned()))
    }

    fn set(&mut self, slot: usize, index: usize, value: f32) -> Result<()> {
        self.on_scene_1()?;
        self.pedal.with(|c| c.set_param(slot, index, value))?;
        if let Some((_, img)) = &mut self.image {
            let at = PARAMS + 100 * slot + 4 * index; // scene 1
            img.raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }

    fn block(slot: usize, code: u32) -> Block {
        let model = catalog::load().by_code(code);
        let params: Vec<&Param> = model.map(|m| m.params.iter().collect()).unwrap_or_default();
        let names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
        let fader = level(&names).or((!params.is_empty()).then_some(0));
        Block {
            label: model.map_or(format!("slot {}", slot + 1), |m| m.name.clone()),
            target: fader.map_or(format!("none:{slot}"), |i| format!("slot:{slot}:{}", params[i].index)),
            power: format!("power:{slot}"),
            knobs: params
                .iter()
                .map(|p| LiveKnob { target: format!("slot:{slot}:{}", p.index), label: p.name.clone() })
                .collect(),
        }
    }
}

/// DisplayMin..DisplayMax, and whether the value is a whole step (an enum or a switch).
fn range(p: &Param) -> (f64, f64, bool) {
    let min = p.min.trim().parse().unwrap_or(0.0);
    let max = p.max.trim().parse().unwrap_or(100.0);
    (min, if max > min { max } else { min + 1.0 }, matches!(p.type_.as_str(), "2" | "3"))
}

impl Default for Ampero2 {
    fn default() -> Self {
        Self::new()
    }
}

impl Driver for Ampero2 {
    fn name(&self) -> &str {
        "ampero2"
    }

    /// The blocks of the loaded patch in screen order, empty slots left out.
    fn live_faders(&mut self, which: &str) -> Result<BTreeMap<u32, LiveFader>> {
        let img = self.image()?;
        let order: Vec<usize> = img.raw[ORDER..ORDER + SLOTS].iter().map(|&s| usize::from(s)).collect();
        let blocks = order
            .into_iter()
            .filter_map(|s| img.slot_codes.get(s).copied().flatten().map(|code| Self::block(s, code)))
            .collect();
        page(which, blocks, ("volume", "PATCH VOL"))
    }

    fn read(&mut self, target: &str) -> Result<Option<f64>> {
        if let Some(s) = one(target, "power") {
            self.image()?;
            let img = &self.image.as_ref().expect("read above").1;
            let on = img.powers.get(self.scene).and_then(|p| p.get(s)).copied().unwrap_or(false);
            return Ok(Some(if on { 0.0 } else { 1.0 }));
        }
        if let Some((s, i)) = two(target, "slot") {
            let Some(p) = self.param(s, i)? else { return Ok(None) };
            let (min, max, _) = range(&p);
            let v = self.value(s, i)?;
            return Ok(Some(((v - min) / (max - min)).clamp(0.0, 1.0)));
        }
        if one(target, "none").is_some() {
            return Ok(None);
        }
        Ok(self.written)
    }

    fn write(&mut self, target: &str, value: f64) -> Result<()> {
        if let Some((s, i)) = two(target, "slot") {
            let Some(p) = self.param(s, i)? else { return unsupported(format!("Ampero II: no parameter {target}")) };
            let (min, max, whole) = range(&p);
            let v = min + value.clamp(0.0, 1.0) * (max - min);
            return self.set(s, i, if whole { v.round() } else { v } as f32);
        }
        if one(target, "none").is_some() {
            return unsupported("Ampero II: this block has no parameters");
        }
        self.on_scene_1()?;
        let v = to_percent(value);
        self.pedal.with(|c| c.set_volume(v))?;
        self.written = Some(f64::from(v) / 100.0);
        Ok(())
    }

    /// An enum or a switch moves one choice per detent: 1/64 of its travel would round back to where it was.
    fn nudge(&mut self, target: &str, detents: i32) -> Result<Option<String>> {
        let Some((s, i)) = two(target, "slot") else { return Ok(None) };
        let Some(p) = self.param(s, i)? else { return Ok(None) };
        let (min, max, whole) = range(&p);
        if !whole {
            return Ok(None);
        }
        let now = self.value(s, i)?;
        let new = (now.round() + f64::from(detents)).clamp(min, max);
        self.set(s, i, new as f32)?;
        Ok(Some(format!("{} {new}", p.name)))
    }

    /// The new muted state: true while the block is off in the current scene.
    fn toggle(&mut self, target: &str) -> Result<bool> {
        let Some(s) = one(target, "power") else { return unsupported(format!("Ampero II: toggle {target}")) };
        self.on_scene_1()?;
        let img = self.image()?;
        if img.slot_codes.get(s).copied().flatten().is_none() {
            return unsupported(format!("Ampero II: slot {} is empty", s + 1));
        }
        let mut powers: Vec<u8> = img.powers[0].iter().map(|&on| u8::from(on)).collect();
        let on = powers[s] == 0;
        powers[s] = u8::from(on);
        self.pedal.with(|c| c.set_powers(0, &powers))?;
        if let Some((_, img)) = &mut self.image {
            img.powers[0][s] = on;
        }
        Ok(!on)
    }

    /// `scene N`, N 1-5: the patch's own scenes (R1-R5).
    fn command(&mut self, _target: &str, name: &str) -> Result<()> {
        let scene = name.strip_prefix("scene ").and_then(|n| n.trim().parse::<usize>().ok());
        match scene {
            Some(n) if (1..=SCENES).contains(&n) => {
                self.pedal.with(|c| c.set_scene(n - 1))?;
                self.scene = n - 1;
                Ok(())
            }
            _ => unsupported(format!("Ampero II: command '{name}'")),
        }
    }

    fn scenes(&mut self) -> Result<Vec<String>> {
        if self.names.is_none() {
            self.names = Some(self.pedal.with(|c| c.patch_names())?);
        }
        Ok(self.names.clone().unwrap_or_default())
    }

    fn current_scene(&mut self) -> Result<Option<usize>> {
        self.pedal.with(|c| c.current()).map(Some)
    }

    fn load_scene(&mut self, index: usize) -> Result<()> {
        self.scenes()?;
        self.pedal.with(|c| c.load_patch(index))?;
        self.written = None;
        self.image = None; // another patch: read it again
        self.read_at = None;
        Ok(())
    }
}
