//! Each driver against a fake of its gear: no device, no daemon, no AppleScript.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mackie_control::defaults::expand;
use mackie_control::drivers::hd8::{self, Client, Hd8};
use mackie_control::drivers::mac::{AppVolume, MacVolume};
use mackie_control::drivers::media::{Media, MediaKey};
use mackie_control::drivers::openrig::{from_db, to_db, AnyOf, OpenRig, Remote, RemoteError};
use mackie_control::drivers::pedal::{Ampero2, AmperoClient, Mk300, Mk300Client};
use mackie_control::drivers::{self, Driver, LiveFader};
use mackie_control::profile::parse_str;
use quantum_hd8::Error;
use serde_json::{json, Value};

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// -- HD 8 ------------------------------------------------------------------------------------------------

/// How a fake client's writes fail.
#[derive(Clone, Copy, PartialEq)]
enum Writes {
    Land,
    /// The socket died: what the HD 8 does after the interface is power-cycled (measured 2026-09-22).
    Dying,
    /// A session the daemon stopped confirming: reads answer, every write times out (measured 2026-09-23
    /// and 2026-09-27).
    Stale,
}

/// What a send without waiting does.
#[derive(Clone, Copy, PartialEq)]
enum Sends {
    /// Waits like a write: the fake has no separate send.
    Wait,
    /// The echo arrives on the socket, to be read later.
    Echo,
    /// Nothing comes back: an aux bus in Mixer Bypass.
    Lost,
}

#[derive(Default)]
struct Ucd {
    values: HashMap<String, f64>,
    loaded: Option<(String, bool)>,
    closed: bool,
    /// Writes sent to the daemon; each unconfirmed one costs the bridge a full second.
    sent: usize,
    /// Values another client changed, sent by the daemon and not yet read off the socket.
    arrived: Vec<(String, f64)>,
}

#[derive(Clone)]
struct FakeClient {
    ucd: Arc<Mutex<Ucd>>,
    writes: Writes,
    sends: Sends,
}

impl FakeClient {
    fn new(writes: Writes) -> Self {
        let values = [("global/mainOutVolume", 0.5), ("global/mute", 0.0)];
        let ucd = Ucd { values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(), ..Ucd::default() };
        FakeClient { ucd: Arc::new(Mutex::new(ucd)), writes, sends: Sends::Wait }
    }

    fn sending(writes: Writes, sends: Sends) -> Self {
        FakeClient { sends, ..FakeClient::new(writes) }
    }

    fn value(&self, path: &str) -> f64 {
        self.ucd.lock().unwrap().values[path]
    }
}

impl Client for FakeClient {
    fn get(&mut self, path: &str) -> Result<f64, Error> {
        self.ucd.lock().unwrap().values.get(path).copied().ok_or_else(|| Error::Unknown(path.into()))
    }

    fn set_raw(&mut self, path: &str, value: f64) -> Result<(), Error> {
        self.ucd.lock().unwrap().sent += 1;
        match self.writes {
            Writes::Land => {
                self.ucd.lock().unwrap().values.insert(path.into(), value);
                Ok(())
            }
            Writes::Dying => Err(Error::Io(io::Error::from_raw_os_error(9))),
            Writes::Stale => Err(Error::WriteNotConfirmed(format!("{path}: not confirmed"))),
        }
    }

    fn send(&mut self, path: &str, value: f64) -> Result<(), Error> {
        match self.sends {
            Sends::Wait => self.set_raw(path, value),
            Sends::Echo => {
                self.ucd.lock().unwrap().arrived.push((path.into(), value));
                Ok(())
            }
            Sends::Lost => Ok(()),
        }
    }

    fn scenes(&mut self) -> Vec<String> {
        vec!["A.scene".into(), "B.scene".into()]
    }

    fn load_scene(&mut self, name: &str, keep_gains: bool) -> Result<(), Error> {
        self.ucd.lock().unwrap().loaded = Some((name.into(), keep_gains));
        Ok(())
    }

    fn close(&mut self) {
        self.ucd.lock().unwrap().closed = true;
    }

    fn catch_up(&mut self) -> Result<(), Error> {
        let mut ucd = self.ucd.lock().unwrap();
        let arrived = std::mem::take(&mut ucd.arrived);
        ucd.values.extend(arrived);
        Ok(())
    }
}

#[test]
fn a_read_takes_in_what_moved_on_the_interface_since_the_last_one() {
    let c = FakeClient::new(Writes::Land);
    let mut d = hd8_on(&c);
    assert_eq!(d.read(MAIN).unwrap(), Some(0.5));
    c.ucd.lock().unwrap().arrived.push((MAIN.into(), 0.9));
    assert_eq!(d.read(MAIN).unwrap(), Some(0.9));
}

#[test]
fn a_fader_write_does_not_wait_for_its_echo() {
    // The daemon takes 35-55 ms to echo a write (measured 2026-11-28): waiting on each one put the HD 8
    // faders behind the hand.
    let c = FakeClient::sending(Writes::Stale, Sends::Echo);
    let mut d = hd8_on(&c);
    for v in [0.6, 0.7, 0.8] {
        d.write(MAIN, v).unwrap();
    }
    assert_eq!(c.ucd.lock().unwrap().sent, 0, "no write waited");
    assert_eq!(d.read(MAIN).unwrap(), Some(0.8));
}

#[test]
fn a_read_answers_what_was_sent_until_the_echo_lands() {
    let c = FakeClient::sending(Writes::Land, Sends::Lost);
    let mut d = hd8_on(&c);
    d.write(MAIN, 0.7).unwrap();
    assert_eq!(d.read(MAIN).unwrap(), Some(0.7));
}

#[test]
fn a_path_nothing_answers_goes_back_to_waiting_and_is_refused() {
    let c = FakeClient::sending(Writes::Stale, Sends::Lost);
    let now = Arc::new(Mutex::new(100.0));
    let n = now.clone();
    let mut d = Hd8::with(Box::new(c.clone()), None, Box::new(move || *n.lock().unwrap()));
    d.write("global/mute", 0.6).unwrap();
    *now.lock().unwrap() += hd8::CONFIRM_WITHIN / 2.0;
    d.write("global/mute", 0.7).unwrap();
    *now.lock().unwrap() += hd8::CONFIRM_WITHIN;
    assert!(d.write("global/mute", 0.8).is_err());
    assert!(d.write("global/mute", 0.9).unwrap_err().0.contains("a moment ago"));
}

fn no_clock() -> Box<dyn Fn() -> f64 + Send> {
    Box::new(|| 0.0)
}

fn hd8_on(c: &FakeClient) -> Hd8 {
    Hd8::with(Box::new(c.clone()), None, no_clock())
}

/// A driver whose first client is `first` and whose reconnects hand over `fresh`, counting the tries.
fn reconnecting(first: Writes, fresh: &FakeClient) -> (Hd8, Arc<Mutex<u32>>) {
    let tries = Arc::new(Mutex::new(0));
    let (t, f) = (tries.clone(), fresh.clone());
    let connect: hd8::Connect = Box::new(move || {
        *t.lock().unwrap() += 1;
        Ok(Box::new(f.clone()) as Box<dyn Client>)
    });
    (Hd8::with(Box::new(FakeClient::new(first)), Some(connect), no_clock()), tries)
}

const MAIN: &str = "global/mainOutVolume";

#[test]
fn hd8_write_is_clamped_and_read_back() {
    let mut d = hd8_on(&FakeClient::new(Writes::Land));
    d.write(MAIN, 2.0).unwrap();
    assert_eq!(d.read(MAIN).unwrap(), Some(1.0));
    d.write(MAIN, -1.0).unwrap();
    assert_eq!(d.read(MAIN).unwrap(), Some(0.0));
}

#[test]
fn hd8_toggle_flips_and_reports() {
    let mut d = hd8_on(&FakeClient::new(Writes::Land));
    assert!(d.toggle("global/mute").unwrap());
    assert_eq!(d.read("global/mute").unwrap(), Some(1.0));
    assert!(!d.toggle("global/mute").unwrap());
}

#[test]
fn hd8_bypass_is_on_while_the_mixer_mode_is_zero_and_flips_it() {
    // Measured 2026-11-29: global/mixerMode 0 is Mixer Bypass, 1 the mixer; both writes are echoed.
    let c = FakeClient::new(Writes::Land);
    c.ucd.lock().unwrap().values.insert("global/mixerMode".into(), 0.0);
    let mut d = hd8_on(&c);
    assert_eq!(d.switches(), [("Bypass", hd8::BYPASS)]);
    assert_eq!(d.read(hd8::BYPASS).unwrap(), Some(1.0));
    assert!(!d.toggle(hd8::BYPASS).unwrap());
    assert_eq!(c.value("global/mixerMode"), 1.0);
    assert!(d.toggle(hd8::BYPASS).unwrap());
    assert_eq!(c.value("global/mixerMode"), 0.0);
}

#[test]
fn hd8_in_bypass_has_only_the_global_targets() {
    let c = FakeClient::new(Writes::Land);
    c.ucd.lock().unwrap().values.insert("global/mixerMode".into(), 0.0);
    let mut d = hd8_on(&c);
    assert!(d.available(MAIN));
    assert!(!d.available("aux/ch10/volume"));
    c.ucd.lock().unwrap().values.insert("global/mixerMode".into(), 1.0);
    assert!(d.available("aux/ch10/volume"));
}

#[test]
fn hd8_bypass_the_daemon_does_not_confirm_is_an_error_not_a_panic() {
    let c = FakeClient::new(Writes::Stale);
    c.ucd.lock().unwrap().values.insert("global/mixerMode".into(), 1.0);
    assert!(hd8_on(&c).toggle(hd8::BYPASS).is_err());
}

#[test]
fn hd8_scenes_lose_the_extension_and_keep_gains() {
    let c = FakeClient::new(Writes::Land);
    let mut d = hd8_on(&c);
    assert_eq!(d.scenes().unwrap(), ["A", "B"]);
    d.load_scene(1).unwrap();
    assert_eq!(c.ucd.lock().unwrap().loaded, Some(("B".into(), true)));
}

#[test]
fn hd8_refuses_a_scene_that_does_not_exist() {
    assert!(hd8_on(&FakeClient::new(Writes::Land)).load_scene(9).is_err());
}

#[test]
fn hd8_reconnects_when_the_socket_died_and_the_write_lands() {
    let fresh = FakeClient::new(Writes::Land);
    let (mut d, _) = reconnecting(Writes::Dying, &fresh);
    d.write(MAIN, 0.25).unwrap();
    assert_eq!(fresh.value(MAIN), 0.25);
}

#[test]
fn hd8_reconnects_before_a_toggle() {
    let fresh = FakeClient::new(Writes::Land);
    let (mut d, _) = reconnecting(Writes::Dying, &fresh);
    assert!(d.toggle("global/mute").unwrap());
    assert_eq!(fresh.value("global/mute"), 1.0);
}

#[test]
fn hd8_reconnects_only_once_per_operation() {
    let (mut d, tries) = reconnecting(Writes::Dying, &FakeClient::new(Writes::Dying));
    assert!(d.write(MAIN, 0.25).is_err());
    assert_eq!(*tries.lock().unwrap(), 1);
}

#[test]
fn hd8_says_why_when_it_cannot_reconnect() {
    let connect: hd8::Connect = Box::new(|| Err("ucdaemon is not answering".into()));
    let mut d = Hd8::with(Box::new(FakeClient::new(Writes::Dying)), Some(connect), no_clock());
    assert!(d.write(MAIN, 0.25).unwrap_err().0.contains("ucdaemon is not answering"));
}

#[test]
fn hd8_without_a_way_to_reconnect_refuses_instead_of_crashing() {
    assert!(hd8_on(&FakeClient::new(Writes::Dying)).write(MAIN, 0.25).is_err());
}

#[test]
fn hd8_closes_the_dead_client_before_reconnecting() {
    let dead = FakeClient::new(Writes::Dying);
    let connect: hd8::Connect = Box::new(|| Ok(Box::new(FakeClient::new(Writes::Land)) as Box<dyn Client>));
    let mut d = Hd8::with(Box::new(dead.clone()), Some(connect), no_clock());
    d.write(MAIN, 0.25).unwrap();
    assert!(dead.ucd.lock().unwrap().closed);
}

#[test]
fn hd8_reconnects_when_a_stale_session_stops_confirming() {
    let fresh = FakeClient::new(Writes::Land);
    let (mut d, _) = reconnecting(Writes::Stale, &fresh);
    d.write(MAIN, 0.25).unwrap();
    assert_eq!(fresh.value(MAIN), 0.25);
}

#[test]
fn hd8_does_not_reconnect_again_and_again_for_a_refused_write() {
    // A write the mixer genuinely refuses (an aux bus in Mixer Bypass) must not reconnect on every fader
    // message.
    let tries = Arc::new(Mutex::new(0));
    let t = tries.clone();
    let connect: hd8::Connect = Box::new(move || {
        *t.lock().unwrap() += 1;
        Ok(Box::new(FakeClient::new(Writes::Stale)) as Box<dyn Client>)
    });
    let now = Arc::new(Mutex::new(100.0));
    let n = now.clone();
    let mut d =
        Hd8::with(Box::new(FakeClient::new(Writes::Stale)), Some(connect), Box::new(move || *n.lock().unwrap()));
    for _ in 0..3 {
        assert!(d.write("aux/ch10/volume", 0.5).is_err());
    }
    assert_eq!(*tries.lock().unwrap(), 1);
    *now.lock().unwrap() += hd8::STALE_RETRY + 1.0;
    assert!(d.write("aux/ch10/volume", 0.5).is_err());
    assert_eq!(*tries.lock().unwrap(), 2);
}

#[test]
fn hd8_does_not_wait_on_a_write_it_already_knows_is_refused() {
    // Each unconfirmed write blocks the drain for a second, so a fader on a refused aux bus froze every
    // other fader while it moved (2026-11-02). Once a path is refused, it is not sent again until
    // STALE_RETRY has passed.
    let fake = FakeClient::new(Writes::Stale);
    let again = fake.clone();
    let connect: hd8::Connect = Box::new(move || Ok(Box::new(again.clone()) as Box<dyn Client>));
    let now = Arc::new(Mutex::new(100.0));
    let n = now.clone();
    let mut d = Hd8::with(Box::new(fake.clone()), Some(connect), Box::new(move || *n.lock().unwrap()));
    assert!(d.write("aux/ch2/volume", 0.5).is_err());
    let sent = fake.ucd.lock().unwrap().sent;
    for _ in 0..5 {
        assert!(d.write("aux/ch2/volume", 0.5).is_err());
    }
    assert_eq!(fake.ucd.lock().unwrap().sent, sent);
    *now.lock().unwrap() += hd8::STALE_RETRY + 1.0;
    assert!(d.write("aux/ch2/volume", 0.5).is_err());
    assert!(fake.ucd.lock().unwrap().sent > sent);
}

#[test]
fn unknown_driver_is_refused() {
    assert!(drivers::build("nope").is_err());
}

// -- Mac -------------------------------------------------------------------------------------------------

#[test]
fn mac_says_why_when_the_output_has_no_system_volume() {
    let mut d = MacVolume::with(Box::new(|_| Ok("missing value".into())));
    assert!(d.read("").unwrap_err().0.contains("audio interface"));
}

#[test]
fn app_reports_nothing_when_the_app_is_not_open() {
    // A closed app must not be asked about its player: AppleScript would launch it (2026-09-22).
    let mut d = AppVolume::with(Box::new(|_| Ok("closed".into())));
    assert_eq!(d.playing("Spotify").unwrap(), None);
}

#[test]
fn app_reports_whether_it_is_playing() {
    let answer = Arc::new(Mutex::new("playing"));
    let a = answer.clone();
    let mut d = AppVolume::with(Box::new(move |_| Ok(a.lock().unwrap().to_string())));
    assert_eq!(d.playing("Spotify").unwrap(), Some(true));
    *answer.lock().unwrap() = "paused";
    assert_eq!(d.playing("Spotify").unwrap(), Some(false));
}

#[test]
fn app_asks_the_player_in_a_single_call() {
    // Two calls cost 234 ms beside the fader writes; one costs 117.
    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let c = calls.clone();
    let mut d = AppVolume::with(Box::new(move |s| {
        c.lock().unwrap().push(s.into());
        Ok("playing".into())
    }));
    d.playing("Spotify").unwrap();
    let calls = calls.lock().unwrap();
    assert!(calls.len() == 1 && calls[0].contains("is running"));
}

// -- Media keys ------------------------------------------------------------------------------------------

fn media(pressed: &Arc<Mutex<Vec<MediaKey>>>) -> Media {
    let p = pressed.clone();
    Media::with(Box::new(move |k| {
        p.lock().unwrap().push(k);
        Ok(())
    }))
}

#[test]
fn media_presses_the_key_for_each_transport_command() {
    let pressed = Arc::new(Mutex::new(Vec::new()));
    let mut d = media(&pressed);
    for name in ["playpause", "next", "previous", "next track", "previous track"] {
        d.command("", name).unwrap();
    }
    assert_eq!(
        *pressed.lock().unwrap(),
        [MediaKey::PlayPause, MediaKey::Next, MediaKey::Previous, MediaKey::Next, MediaKey::Previous]
    );
}

#[test]
fn media_has_no_stop_key() {
    let pressed = Arc::new(Mutex::new(Vec::new()));
    let err = media(&pressed).command("", "stop").unwrap_err();
    assert!(err.0.contains("no media key for 'stop'"));
    assert!(pressed.lock().unwrap().is_empty());
}

#[test]
fn media_says_why_the_system_refused_the_key() {
    let mut d = Media::with(Box::new(|_| Err("not allowed".into())));
    assert_eq!(d.command("", "playpause").unwrap_err().0, "media: not allowed");
}

#[test]
fn media_toggle_is_play_pause_and_reports_no_player_state() {
    let pressed = Arc::new(Mutex::new(Vec::new()));
    let mut d = media(&pressed);
    d.toggle("").unwrap();
    assert_eq!(*pressed.lock().unwrap(), [MediaKey::PlayPause]);
    assert_eq!(d.playing("").unwrap(), None);
}

#[test]
fn media_keys_are_known_with_their_transport_buttons() {
    assert!(drivers::KNOWN.contains(&"media"));
    assert_eq!(drivers::buttons("media"), [("play", "playpause"), ("forward", "next"), ("rewind", "previous")]);
    assert_eq!(mackie_control::editor::title("media"), "Media keys");
}

// -- MK-300 ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct Pedal {
    vol: Option<u16>,
    loaded: Option<usize>,
    names: Vec<String>,
    name_reads: u32,
    current: usize,
    /// The MK-300's 448-byte edit buffer, or the Ampero's patch image.
    raw: Vec<u8>,
    image_reads: u32,
    /// The Ampero scene on now, 0-based.
    scene: usize,
    /// Every Ampero (slot, param, value) and (scene, powers) sent.
    params: Vec<(usize, usize, f32)>,
    powers: Vec<(usize, Vec<u8>)>,
    scenes_set: Vec<usize>,
}

/// An MK-300 preset: chain AMP, DLY, then the other nine blocks; DLY off; AMP Gain 57, Level 63; DLY
/// Time 500; volume `vol`.
fn mk300_preset(vol: u16) -> Vec<u8> {
    use mvave_mk300::mk300::{enabled_offset, knob_offset, OFF_CHAIN, OFF_VOL, SIZE};
    let mut raw = vec![0u8; SIZE];
    raw[OFF_VOL..OFF_VOL + 2].copy_from_slice(&vol.to_le_bytes());
    let chain = [4u8, 8, 0, 1, 2, 3, 5, 6, 7, 9, 10];
    raw[OFF_CHAIN..OFF_CHAIN + 11].copy_from_slice(&chain);
    for b in 0..11 {
        raw[enabled_offset(b)] = u8::from(b != 8);
    }
    for (b, k, v) in [(4, 0, 57i16), (4, 1, 63), (8, 0, 500)] {
        raw[knob_offset(b, k)..knob_offset(b, k) + 2].copy_from_slice(&v.to_le_bytes());
    }
    raw
}

/// An Ampero patch: Comprosso (code 0) in slot 0, Analog Delay M in slot 3 shown first; the delay off in
/// scene 1; Comprosso Output 80, delay Time 500, Level 50.
fn ampero_patch() -> Vec<u8> {
    let mut raw = vec![0u8; hotone_ampero2::patch::IMAGE_LEN];
    raw[176..188].copy_from_slice(&[3, 1, 2, 0, 4, 5, 6, 7, 8, 9, 10, 11]);
    for s in 0..12 {
        let code: u32 = match s {
            0 => 0,
            3 => 184_549_402,
            _ => u32::MAX,
        };
        raw[200 + 4 * s..204 + 4 * s].copy_from_slice(&code.to_le_bytes());
    }
    raw[6256] = 1; // slot 0 on in scene 1, slot 3 off
    for (s, i, v) in [(0usize, 1usize, 80f32), (3, 1, 500.0), (3, 3, 50.0)] {
        let at = 256 + 100 * s + 4 * i;
        raw[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    raw
}

#[derive(Clone)]
struct FakePedal(Arc<Mutex<Pedal>>);

impl FakePedal {
    fn new(vol: Option<u16>, names: &[&str]) -> Self {
        FakePedal(Arc::new(Mutex::new(Pedal {
            vol,
            names: names.iter().map(|s| s.to_string()).collect(),
            ..Pedal::default()
        })))
    }

    fn get(&self) -> std::sync::MutexGuard<'_, Pedal> {
        self.0.lock().unwrap()
    }
}

impl Mk300Client for FakePedal {
    fn preset(&mut self) -> Result<Vec<u8>, String> {
        let mut p = self.get();
        p.image_reads += 1;
        if p.raw.is_empty() {
            p.raw = mk300_preset(p.vol.unwrap_or(0));
        }
        Ok(p.raw.clone())
    }
    fn set_u8(&mut self, offset: usize, v: u8) -> Result<(), String> {
        self.get().raw[offset] = v;
        Ok(())
    }
    fn set_u16(&mut self, offset: usize, v: i64) -> Result<(), String> {
        let mut p = self.get();
        if offset == mvave_mk300::mk300::OFF_VOL {
            p.vol = Some(v as u16);
        }
        p.raw[offset..offset + 2].copy_from_slice(&(v as i16).to_le_bytes());
        Ok(())
    }
    fn preset_names(&mut self) -> Result<Vec<String>, String> {
        let mut p = self.get();
        p.name_reads += 1;
        Ok(p.names.clone())
    }
    fn load_preset(&mut self, index: usize) -> Result<(), String> {
        self.get().loaded = Some(index);
        Ok(())
    }
    fn current(&mut self) -> Result<usize, String> {
        Ok(self.get().current)
    }
}

impl AmperoClient for FakePedal {
    fn set_volume(&mut self, v: u16) -> Result<(), String> {
        self.get().vol = Some(v);
        Ok(())
    }
    fn patch_names(&mut self) -> Result<Vec<String>, String> {
        Ok(self.get().names.clone())
    }
    fn load_patch(&mut self, index: usize) -> Result<(), String> {
        self.get().loaded = Some(index);
        Ok(())
    }
    fn current(&mut self) -> Result<usize, String> {
        Ok(self.get().current)
    }
    fn patch(&mut self, _index: usize) -> Result<Vec<u8>, String> {
        let mut p = self.get();
        p.image_reads += 1;
        if p.raw.is_empty() {
            p.raw = ampero_patch();
        }
        Ok(p.raw.clone())
    }
    fn scene(&mut self) -> Result<usize, String> {
        Ok(self.get().scene)
    }
    fn set_scene(&mut self, scene: usize) -> Result<(), String> {
        let mut p = self.get();
        p.scene = scene;
        p.scenes_set.push(scene);
        Ok(())
    }
    fn set_param(&mut self, slot: usize, index: usize, value: f32) -> Result<(), String> {
        self.get().params.push((slot, index, value));
        Ok(())
    }
    fn set_powers(&mut self, scene: usize, powers: &[u8]) -> Result<(), String> {
        self.get().powers.push((scene, powers.to_vec()));
        Ok(())
    }
}

fn mk300(fake: &FakePedal) -> Mk300 {
    let f = fake.clone();
    Mk300::with(Box::new(move || Ok(Box::new(f.clone()) as Box<dyn Mk300Client>)))
}

fn mk300_fake() -> FakePedal {
    FakePedal::new(Some(70), &["CLEAN", "CRUNCH", "LEAD"])
}

fn ampero(fake: &FakePedal) -> Ampero2 {
    let f = fake.clone();
    Ampero2::with(Box::new(move || Ok(Box::new(f.clone()) as Box<dyn AmperoClient>)))
}

fn ampero_fake() -> FakePedal {
    FakePedal::new(None, &["DET-LUGA", "AMBIENT"])
}

#[test]
fn mk300_volume_reads_and_writes_as_0_to_1() {
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    assert!(approx(d.read("volume").unwrap().unwrap(), 0.70));
    d.write("volume", 0.42).unwrap();
    assert_eq!(fake.get().vol, Some(42));
}

#[test]
fn mk300_scenes_are_its_presets() {
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    assert_eq!(d.scenes().unwrap(), ["CLEAN", "CRUNCH", "LEAD"]);
    d.load_scene(2).unwrap();
    assert_eq!(fake.get().loaded, Some(2));
}

#[test]
fn mk300_unplugged_is_unsupported_not_a_crash() {
    let mut d = Mk300::with(Box::new(|| Err("no MIDI port containing 'USB Composite Device'".into())));
    assert!(d.read("volume").unwrap_err().0.contains("MK-300"));
}

#[test]
fn mk300_reconnects_once_it_is_plugged_in() {
    let mut tries = 0;
    let mut d = Mk300::with(Box::new(move || {
        tries += 1;
        if tries == 1 {
            return Err("not there yet".into());
        }
        Ok(Box::new(mk300_fake()) as Box<dyn Mk300Client>)
    }));
    assert!(d.read("volume").is_err());
    assert!(approx(d.read("volume").unwrap().unwrap(), 0.70));
}

#[test]
fn mk300_reads_the_preset_names_once() {
    // Reading the 160 names takes a second on the real pedal (measured 2026-09-22); doing it on every arrow
    // press would stall the surface.
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    d.scenes().unwrap();
    d.scenes().unwrap();
    d.load_scene(1).unwrap();
    assert_eq!(fake.get().name_reads, 1);
}

#[test]
fn mk300_names_lose_their_padding() {
    let fake = FakePedal::new(Some(70), &["UK Clean ", "UK OD "]);
    assert_eq!(mk300(&fake).scenes().unwrap(), ["UK Clean", "UK OD"]);
}

#[test]
fn mk300_says_which_preset_is_loaded() {
    let fake = mk300_fake();
    fake.get().current = 2;
    assert_eq!(mk300(&fake).current_scene().unwrap(), Some(2));
}

#[test]
fn mk300_blocks_are_faders_in_signal_order_over_two_pages() {
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    let first = d.live_faders("blocks 1").unwrap();
    assert_eq!(first.len(), 8);
    assert_eq!(first[&1].label, "1J120_CL"); // AMP model 0
    assert_eq!(first[&1].target, "knob:4:1"); // its Level knob
    assert_eq!(first[&1].mute.as_deref(), Some("power:4"));
    let knobs: Vec<&str> = first[&1].knobs.iter().map(|k| k.label.as_str()).collect();
    assert_eq!(knobs[..2], ["Gain", "Level"]);
    assert_eq!(first[&2].label, "Clean"); // DLY model 0, second in the chain
    assert_eq!(first[&2].target, "knob:8:2"); // no Level: its Mix
    let second = d.live_faders("blocks 2").unwrap();
    let labels: Vec<(u32, &str)> = second.iter().map(|(n, f)| (*n, f.label.as_str())).collect();
    assert_eq!(labels, [(1, "Chorus"), (2, "Room"), (3, "VOL"), (8, "PRESET VOL")]);
    assert_eq!(second[&8].target, "volume");
}

#[test]
fn mk300_block_mute_is_its_power_and_the_knob_level_is_0_to_100() {
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    assert_eq!(d.read("power:8").unwrap(), Some(1.0)); // DLY is off
    assert!(!d.toggle("power:8").unwrap()); // on now: not muted
    assert_eq!(fake.get().raw[mvave_mk300::mk300::enabled_offset(8)], 1);
    assert!(approx(d.read("knob:4:1").unwrap().unwrap(), 0.63));
    d.write("knob:4:1", 0.5).unwrap();
    assert_eq!(fake.get().raw[mvave_mk300::mk300::knob_offset(4, 1)], 50);
}

#[test]
fn mk300_knobs_move_one_raw_unit_per_detent() {
    // Nobody has measured the knob ranges (a delay Time is in ms): one unit per detent is always safe.
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    assert_eq!(d.nudge("knob:8:0", 3).unwrap().as_deref(), Some("Time 503"));
    assert_eq!(d.nudge("knob:4:0", -2).unwrap().as_deref(), Some("Gain 55"));
    let at = mvave_mk300::mk300::knob_offset(8, 0);
    let raw = fake.get().raw.clone();
    assert_eq!(i16::from_le_bytes([raw[at], raw[at + 1]]), 503);
    assert_eq!(d.nudge("volume", 1).unwrap(), None);
}

#[test]
fn mk300_reads_the_edit_buffer_at_most_once_a_second() {
    let fake = mk300_fake();
    let mut d = mk300(&fake);
    d.live_faders("blocks 1").unwrap();
    d.read("knob:4:1").unwrap();
    d.read("power:4").unwrap();
    assert_eq!(fake.get().image_reads, 1);
}

// -- Ampero II -------------------------------------------------------------------------------------------

#[test]
fn ampero_blocks_are_faders_in_screen_order() {
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    let first = d.live_faders("blocks 1").unwrap();
    let labels: Vec<(u32, &str, &str)> = first.iter().map(|(n, f)| (*n, f.label.as_str(), f.target.as_str())).collect();
    // The delay is in slot 3 but shows first; empty slots are left out; the fader is Level, else Output.
    assert_eq!(labels, [(1, "Analog Delay M", "slot:3:3"), (2, "Comprosso", "slot:0:1")]);
    assert_eq!(first[&1].mute.as_deref(), Some("power:3"));
    let knobs: Vec<&str> = first[&1].knobs.iter().map(|k| k.label.as_str()).collect();
    assert_eq!(knobs, ["Mix", "Time", "Feedback", "Level", "Sync", "Trail"]);
    let second = d.live_faders("blocks 2").unwrap();
    assert_eq!(second.keys().copied().collect::<Vec<_>>(), [8]);
    assert_eq!(second[&8].label, "PATCH VOL");
}

#[test]
fn ampero_params_are_display_units_over_the_catalog_range() {
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    assert!(approx(d.read("slot:3:1").unwrap().unwrap(), (500.0 - 20.0) / (4000.0 - 20.0)));
    d.write("slot:3:3", 0.25).unwrap();
    assert_eq!(fake.get().params, [(3, 3, 25.0)]);
    assert!(approx(d.read("slot:3:3").unwrap().unwrap(), 0.25)); // the cache follows the write
}

#[test]
fn ampero_block_mute_flips_one_slot_of_scene_1() {
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    assert_eq!(d.read("power:3").unwrap(), Some(1.0)); // off
    assert!(!d.toggle("power:3").unwrap()); // on now
    let mut want = vec![0u8; 12];
    want[0] = 1;
    want[3] = 1;
    assert_eq!(fake.get().powers, [(0, want)]);
    assert_eq!(d.read("power:3").unwrap(), Some(0.0));
    assert!(d.toggle("power:5").is_err()); // an empty slot
}

#[test]
fn ampero_refuses_every_edit_off_scene_1() {
    // Firmware V1.7.0 halts on an edit in scenes 2-5 (pedal-drivers SCENE1_ONLY).
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    d.live_faders("blocks 1").unwrap();
    fake.get().scene = 2; // picked on the pedal a moment ago
    assert!(d.write("slot:3:3", 0.5).unwrap_err().0.contains("scene 1"));
    assert!(d.toggle("power:3").is_err());
    assert!(d.write("volume", 0.5).is_err());
    assert!(d.nudge("slot:3:4", 1).is_err());
    let p = fake.get();
    assert!(p.params.is_empty() && p.powers.is_empty() && p.vol.is_none());
}

#[test]
fn ampero_r_buttons_are_the_patch_scenes() {
    assert_eq!(drivers::buttons("ampero2"), [("rec", "scene {n}")]);
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    d.command("", "scene 3").unwrap();
    assert_eq!(fake.get().scenes_set, [2]);
    assert!(d.command("", "scene 6").is_err());
}

#[test]
fn ampero_a_switch_moves_one_step_per_detent() {
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    assert_eq!(d.nudge("slot:3:4", 1).unwrap().as_deref(), Some("Sync 1"));
    assert_eq!(d.nudge("slot:3:4", 5).unwrap().as_deref(), Some("Sync 1")); // held at its max
    assert_eq!(d.nudge("slot:3:1", 1).unwrap(), None); // continuous: the bridge's STEP
}

#[test]
fn ampero_volume_is_write_only_so_read_is_none_until_written() {
    // The protocol has no query for the patch volume: a fader on it cannot take over, so read answers None
    // (the bridge then applies at once) and, after a write, the value it wrote.
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    assert_eq!(d.read("volume").unwrap(), None);
    d.write("volume", 0.30).unwrap();
    assert_eq!(fake.get().vol, Some(30));
    assert!(approx(d.read("volume").unwrap().unwrap(), 0.30));
}

#[test]
fn ampero_forgets_the_volume_when_a_patch_loads() {
    // The volume belongs to the patch: a new patch brings its own.
    let mut d = ampero(&ampero_fake());
    d.write("volume", 0.30).unwrap();
    d.load_scene(1).unwrap();
    assert_eq!(d.read("volume").unwrap(), None);
}

#[test]
fn ampero_scenes_are_its_patches() {
    let fake = ampero_fake();
    let mut d = ampero(&fake);
    assert_eq!(d.scenes().unwrap(), ["DET-LUGA", "AMBIENT"]);
    d.load_scene(1).unwrap();
    assert_eq!(fake.get().loaded, Some(1));
}

#[test]
fn ampero_says_which_patch_is_loaded() {
    let fake = ampero_fake();
    fake.get().current = 1;
    assert_eq!(ampero(&fake).current_scene().unwrap(), Some(1));
}

#[test]
fn both_pedals_are_known_and_ship_a_bank() {
    for name in ["mk300", "ampero2"] {
        assert!(drivers::KNOWN.contains(&name));
        let pages: Vec<Option<String>> = drivers::default_banks(name).into_iter().map(|b| b.live).collect();
        assert_eq!(pages, [Some("blocks 1".into()), Some("blocks 2".into())]);
    }
}

// -- OpenRig ---------------------------------------------------------------------------------------------

/// How a fake MCP server behaves.
#[derive(Clone, Copy, PartialEq)]
enum Server {
    Up,
    /// OpenRig restarted: the old session is gone until connect() runs again.
    Restarted,
    Down,
    /// Every tool call is refused.
    Refusing,
}

struct Rig {
    strips: Vec<Value>,
    connects: u32,
    reads: u32,
    alive: bool,
    server: Server,
}

#[derive(Clone)]
struct FakeJovee(Arc<Mutex<Rig>>);

impl FakeJovee {
    fn new(server: Server) -> Self {
        let strips = vec![
            json!({"id": "out:24,25@hd8", "name": "FRFR (ADAT out 11/12)", "gain_db": -16.3, "muted": true}),
            json!({"id": "out:4,5@hd8", "name": "SYN-5050 (Out 5/6)", "gain_db": -29.5, "muted": false}),
            json!({"id": "out:8,9@hd8", "name": "SYN-2 FX RETURN L/R (Out 9/10)", "gain_db": 0.0, "muted": false}),
            json!({"id": "out:2@hd8", "name": "SYN-2 INST IN (Out 3)", "gain_db": 0.0, "muted": false}),
        ];
        FakeJovee(Arc::new(Mutex::new(Rig {
            strips,
            connects: 0,
            reads: 0,
            alive: server != Server::Restarted,
            server,
        })))
    }

    /// Every strip an output, plus one input.
    fn with_directions() -> Self {
        let mcp = FakeJovee::new(Server::Up);
        {
            let mut r = mcp.rig();
            for s in r.strips.iter_mut() {
                s["direction"] = json!("output");
            }
            r.strips.push(
                json!({"id": "in:0@hd8", "name": "GUITARRA 1", "gain_db": 0.0, "muted": false, "direction": "input"}),
            );
        }
        mcp
    }

    fn rig(&self) -> std::sync::MutexGuard<'_, Rig> {
        self.0.lock().unwrap()
    }

    fn driver(&self) -> OpenRig {
        OpenRig::with(Box::new(self.clone()))
    }
}

impl Remote for FakeJovee {
    fn connect(&mut self) -> Result<(), RemoteError> {
        let mut r = self.rig();
        if r.server == Server::Down {
            return Err(RemoteError::Down("connection refused".into()));
        }
        r.connects += 1;
        r.alive = true;
        Ok(())
    }

    fn mixer(&mut self) -> Result<Value, RemoteError> {
        let mut r = self.rig();
        r.reads += 1;
        match r.server {
            Server::Down => Err(RemoteError::Down("connection refused".into())),
            _ if !r.alive => Err(RemoteError::Down("session expired".into())),
            _ => Ok(json!({"strips": r.strips})),
        }
    }

    fn dispatch(&mut self, command: Value) -> Result<Vec<Value>, RemoteError> {
        let mut r = self.rig();
        if r.server == Server::Refusing {
            return Err(RemoteError::Refused("strip not found".into()));
        }
        // JoVee's command JSON: the leaf variant alone, {"SetMixerFader": {...}} (its Command is untagged).
        let (name, args) = command.as_object().and_then(|m| m.iter().next()).expect("a mixer command");
        let s = r.strips.iter_mut().find(|s| s["id"] == args["strip"]).expect("a known strip");
        match name.as_str() {
            "SetMixerFader" => s["gain_db"] = json!(args["gain_db"].as_f64().unwrap().clamp(-60.0, 12.0)),
            "SetMixerMute" => s["muted"] = args["muted"].clone(),
            _ => return Err(RemoteError::Refused(format!("unknown command {name}"))),
        }
        Ok(Vec::new())
    }
}

fn live(target: &str, label: &str, group: &str) -> LiveFader {
    LiveFader {
        target: target.into(),
        label: label.into(),
        group: group.into(),
        mute: Some(format!("mute:{target}")),
        knobs: Vec::new(),
    }
}

#[test]
fn fader_travel_is_linear_in_db_over_openrigs_range() {
    assert_eq!(to_db(0.0), -60.0);
    assert_eq!(to_db(1.0), 12.0);
    assert!(approx(to_db(5.0 / 6.0), 0.0));
    assert_eq!(to_db(7.0), 12.0);
    assert!(approx(from_db(to_db(0.42)), 0.42));
}

#[test]
fn write_reaches_the_strip_named_by_its_prefix_and_reads_back() {
    let mcp = FakeJovee::new(Server::Up);
    let mut d = mcp.driver();
    d.write("FRFR", 5.0 / 6.0).unwrap();
    assert!(approx(mcp.rig().strips[0]["gain_db"].as_f64().unwrap(), 0.0));
    assert!(approx(d.read("FRFR").unwrap().unwrap(), 5.0 / 6.0));
}

#[test]
fn a_strip_can_be_named_by_its_full_id() {
    let mut d = FakeJovee::new(Server::Up).driver();
    assert!(approx(d.read("out:4,5@hd8").unwrap().unwrap(), from_db(-29.5)));
}

#[test]
fn toggle_flips_the_strip_mute_and_reports_it() {
    let mcp = FakeJovee::new(Server::Up);
    let mut d = mcp.driver();
    assert!(!d.toggle("FRFR").unwrap());
    assert_eq!(mcp.rig().strips[0]["muted"], json!(false));
    assert!(d.toggle("FRFR").unwrap());
}

#[test]
fn an_ambiguous_name_is_refused_not_guessed() {
    let mut d = FakeJovee::new(Server::Up).driver();
    assert!(d.write("SYN-2", 0.5).unwrap_err().0.contains("FX RETURN"));
}

#[test]
fn an_unknown_strip_is_unsupported() {
    assert!(FakeJovee::new(Server::Up).driver().read("NOPE").is_err());
}

#[test]
fn a_lost_session_reconnects_once_and_the_read_lands() {
    let mcp = FakeJovee::new(Server::Restarted);
    let mut d = mcp.driver();
    assert!(approx(d.read("SYN-5050").unwrap().unwrap(), from_db(-29.5)));
    assert_eq!(mcp.rig().connects, 1);
}

#[test]
fn openrig_not_running_is_unsupported_not_a_crash() {
    let mut d = FakeJovee::new(Server::Down).driver();
    assert!(d.read("FRFR").unwrap_err().0.contains("no JoVee app serves the mixer"));
}

#[test]
fn a_refused_command_is_unsupported() {
    assert!(FakeJovee::new(Server::Refusing).driver().write("FRFR", 0.5).is_err());
}

#[test]
fn the_driver_is_registered() {
    assert_eq!(drivers::build("openrig").unwrap().name(), "openrig");
}

#[test]
fn mute_target_reads_the_mute_the_lamp_needs() {
    let mut d = FakeJovee::new(Server::Up).driver();
    assert_eq!(d.read("mute:FRFR").unwrap(), Some(1.0));
    assert!(!d.toggle("mute:FRFR").unwrap());
    assert_eq!(d.read("mute:FRFR").unwrap(), Some(0.0));
}

#[test]
fn live_faders_follow_the_strips_openrig_has_now() {
    let mcp = FakeJovee::with_directions();
    let mut d = mcp.driver();
    let out = d.live_faders("output").unwrap();
    let labels: Vec<&str> = out.values().map(|f| f.label.as_str()).take(2).collect();
    assert_eq!(labels, ["FRFR (ADAT out 11/12)", "SYN-5050 (Out 5/6)"]);
    assert_eq!(out[&1], live("out:24,25@hd8", "FRFR (ADAT out 11/12)", "out"));
    assert_eq!(d.live_faders("input").unwrap(), BTreeMap::from([(1, live("in:0@hd8", "GUITARRA 1", "in"))]));
    {
        let mut r = mcp.rig();
        r.strips = r.strips[1..2].to_vec(); // another project opened
    }
    let now = d.live_faders("output").unwrap();
    assert_eq!(now.keys().copied().collect::<Vec<_>>(), [1]);
    assert_eq!(now[&1].target, "out:4,5@hd8");
}

#[test]
fn openrig_banks_are_live_and_expand_from_a_bare_bank() {
    let p = expand(parse_str("banks: [{driver: openrig}]").unwrap()).unwrap();
    let banks: Vec<(&str, Option<&str>, usize)> =
        p.banks.iter().map(|b| (b.name.as_str(), b.live.as_deref(), b.faders.len())).collect();
    assert_eq!(banks, [("JoVee", Some("output"), 0), ("JoVee", Some("input"), 0)]);
}

#[test]
fn jovee_has_no_scenes_its_outputs_and_inputs_are_two_pages() {
    let mut d = FakeJovee::with_directions().driver();
    assert!(d.scenes().unwrap().is_empty());
    assert_eq!(d.live_faders("output").unwrap()[&1].target, "out:24,25@hd8");
    assert_eq!(d.live_faders("mixer").unwrap()[&1].target, "out:24,25@hd8", "older profiles get the outputs");
    assert_eq!(d.live_faders("input").unwrap(), BTreeMap::from([(1, live("in:0@hd8", "GUITARRA 1", "in"))]));
}

/// A JoVee app that answers MCP but not the mixer, as the Tone does (measured 2026-11-30).
struct NoMixer;

impl Remote for NoMixer {
    fn connect(&mut self) -> Result<(), RemoteError> {
        Ok(())
    }

    fn mixer(&mut self) -> Result<Value, RemoteError> {
        Err(RemoteError::Refused("the Tone answers no MixerState read".into()))
    }

    fn dispatch(&mut self, _: Value) -> Result<Vec<Value>, RemoteError> {
        Err(RemoteError::Refused("no".into()))
    }
}

#[test]
fn the_mixer_is_read_from_whichever_jovee_app_is_open() {
    // On 2026-11-30 JoVee Studio was open on 4133 and the bridge asked only the Rig's 4123: no JoVee bank.
    let studio = FakeJovee::new(Server::Up);
    let apps: Vec<Box<dyn Remote>> =
        vec![Box::new(FakeJovee::new(Server::Down)), Box::new(NoMixer), Box::new(studio.clone())];
    let mut d = OpenRig::with(Box::new(AnyOf::new(apps)));
    assert_eq!(d.present(), Some(true));
    d.write("FRFR", from_db(-6.0)).unwrap();
    assert!((to_db(d.read("FRFR").unwrap().unwrap()) + 6.0).abs() < 0.01);
}

#[test]
fn no_jovee_app_serving_the_mixer_is_absent() {
    let apps: Vec<Box<dyn Remote>> = vec![Box::new(FakeJovee::new(Server::Down)), Box::new(NoMixer)];
    let mut d = OpenRig::with(Box::new(AnyOf::new(apps)));
    assert_eq!(d.present(), Some(false));
    assert!(d.read("FRFR").is_err());
}

#[test]
fn one_mixer_read_serves_a_whole_bank() {
    // Each MCP round trip to JoVee Studio takes ~33 ms (measured 2026-11-30): sixteen of them on a bank
    // change froze the surface for half a second.
    let mcp = FakeJovee::new(Server::Up);
    let mut d = OpenRig::cached(Box::new(mcp.clone()), Duration::from_secs(60));
    for _ in 0..8 {
        d.read("FRFR").unwrap();
        d.read("mute:SYN-5050").unwrap();
    }
    assert_eq!(mcp.rig().reads, 1);
}

#[test]
fn a_read_after_a_write_answers_what_was_sent() {
    let mcp = FakeJovee::new(Server::Up);
    let mut d = OpenRig::cached(Box::new(mcp.clone()), Duration::from_secs(60));
    d.write("FRFR", from_db(-6.0)).unwrap();
    assert!(approx(d.read("FRFR").unwrap().unwrap(), from_db(-6.0)));
    assert_eq!(mcp.rig().reads, 1);
}

#[test]
fn a_fader_write_lands_from_the_writer_thread() {
    let mcp = FakeJovee::new(Server::Up);
    let mut d = OpenRig::writing_from(Box::new(mcp.clone()), Box::new(mcp.clone()));
    for db in [-20.0, -12.0, -6.0] {
        d.write("FRFR", from_db(db)).unwrap();
    }
    let landed = || {
        let r = mcp.rig();
        r.strips.iter().any(|s| s["name"].as_str().unwrap().starts_with("FRFR") && s["gain_db"].as_f64() == Some(-6.0))
    };
    let start = std::time::Instant::now();
    while !landed() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(landed(), "the last value reached the mixer");
}

/// A JoVee app that hangs on every call, as a debug build being restarted did (2026-11-30).
#[derive(Clone)]
struct Hung(FakeJovee);

impl Remote for Hung {
    fn connect(&mut self) -> Result<(), RemoteError> {
        self.0.connect()
    }

    fn mixer(&mut self) -> Result<Value, RemoteError> {
        std::thread::sleep(Duration::from_secs(3));
        self.0.mixer()
    }

    fn dispatch(&mut self, command: Value) -> Result<Vec<Value>, RemoteError> {
        std::thread::sleep(Duration::from_secs(3));
        self.0.dispatch(command)
    }
}

fn eventually(what: impl Fn() -> bool) -> bool {
    let start = std::time::Instant::now();
    while !what() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    what()
}

#[test]
fn the_bridge_reads_the_mixer_from_the_mirror_without_asking_jovee() {
    let jovee = FakeJovee::new(Server::Up);
    let mut d = OpenRig::mirroring(Box::new(jovee.clone()), Box::new(jovee.clone()), Duration::from_millis(10));
    assert!(eventually(|| jovee.rig().reads > 0));
    assert!(eventually(|| jovee.rig().reads > 1));
    assert!(d.read("FRFR").is_ok());
    assert_eq!(d.present(), Some(true));
    let reads = jovee.rig().reads;
    d.write("FRFR", from_db(-6.0)).unwrap();
    assert!((to_db(d.read("FRFR").unwrap().unwrap()) - -6.0).abs() < 1e-9, "a read after a write answers it");
    assert!(eventually(|| jovee.rig().strips.iter().any(|s| s["gain_db"].as_f64() == Some(-6.0))));
    let was = d.read("mute:FRFR").unwrap() == Some(1.0);
    assert_eq!(d.toggle("mute:FRFR").unwrap(), !was);
    let frfr_muted = || {
        jovee.rig().strips.iter().any(|s| s["name"].as_str().unwrap().starts_with("FRFR") && s["muted"] == json!(!was))
    };
    assert!(eventually(frfr_muted));
    assert!(jovee.rig().reads >= reads, "reads come from the mirror thread only");
}

#[test]
fn a_hung_jovee_never_blocks_the_bridge() {
    let jovee = FakeJovee::new(Server::Up);
    let hung = Hung(jovee.clone());
    let mut d = OpenRig::mirroring(Box::new(hung.clone()), Box::new(hung), Duration::from_millis(10));
    let start = std::time::Instant::now();
    assert!(d.read("FRFR").is_err(), "nothing read yet: the bank is not there");
    let _ = d.write("FRFR", 0.5);
    let _ = d.toggle("mute:FRFR");
    let _ = d.live_faders("mixer");
    assert_eq!(d.present(), Some(false));
    assert!(start.elapsed() < Duration::from_millis(100), "took {:?}", start.elapsed());
}

#[test]
fn no_jovee_app_leaves_the_mirror_empty() {
    let down = FakeJovee::new(Server::Down);
    let mut d = OpenRig::mirroring(Box::new(down.clone()), Box::new(down), Duration::from_millis(10));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(d.present(), Some(false));
    assert!(d.live_faders("mixer").unwrap_err().0.contains("no JoVee app serves the mixer"));
}
