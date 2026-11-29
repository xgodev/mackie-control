//! What the bridge hands the GUI: a snapshot of the bank on screen, the changes the surface made, and the
//! commands the panel sends back.

use crate::common;

use std::collections::HashMap;

use common::*;
use mackie_control::bridge::Factory;
use mackie_control::profile::parse_str;
use mackie_control::protocol as p;
use mackie_control::view::snapshot;
use mackie_view::{Change, Command, Reading, Snapshot, Switch};

fn factory(fake: &Fake) -> Factory {
    let f = fake.clone();
    Box::new(move |name| Ok(f.driver(name)))
}

fn shot(yaml: &str, fake: &Fake, b: &mackie_control::bridge::Bridge) -> Snapshot {
    let profile = parse_str(yaml).unwrap();
    snapshot(&profile, &b.facts(), &mut HashMap::new(), &mut factory(fake))
}

#[test]
fn the_snapshot_shows_the_bank_on_screen_with_its_values() {
    let fake = Fake::new();
    let yaml = profile();
    let (b, _) = bridge(&yaml, &fake);
    let s = shot(&yaml, &fake, &b);
    assert_eq!(s.banks, ["rig", "mac"]);
    assert_eq!(s.bank, 0);
    let strips: Vec<(u32, &str, Option<f64>)> =
        s.strips.iter().map(|st| (st.fader, st.label.as_str(), st.value)).collect();
    assert_eq!(strips, [(1, "MAIN", Some(0.5)), (2, "PHONES", Some(0.4)), (5, "G1", Some(0.2)), (6, "G2", Some(0.8))]);
}

#[test]
fn the_snapshot_shows_mute_and_solo_as_the_bridge_left_them() {
    let fake = Fake::new();
    let yaml = profile();
    let (mut b, _) = bridge(&yaml, &fake);
    b.mute(2); // no mute parameter: zeroed and remembered
    b.solo(5);
    let s = shot(&yaml, &fake, &b);
    let state: Vec<(u32, bool, bool)> = s.strips.iter().map(|st| (st.fader, st.muted, st.soloed)).collect();
    assert_eq!(state, [(1, false, false), (2, true, false), (5, false, true), (6, true, false)]);
}

#[test]
fn a_value_that_cannot_be_read_is_shown_as_unknown_not_as_zero() {
    let fake = Fake::new();
    let yaml = profile();
    let (b, _) = bridge(&yaml, &fake);
    fake.get().blind = true;
    let s = shot(&yaml, &fake, &b);
    assert!(s.strips.iter().all(|st| st.value.is_none()));
}

#[test]
fn the_snapshot_lists_the_scenes_of_the_device() {
    let fake = Fake::new();
    let (mut b, _) = bridge(SCENES_PROFILE, &fake);
    b.load_scene_at(1);
    let s = shot(SCENES_PROFILE, &fake, &b);
    assert_eq!((s.scenes.clone(), s.scene), (vec!["ONE".to_string(), "TWO".to_string()], Some(1)));
}

#[test]
fn the_snapshot_shows_the_knobs_and_the_player() {
    let fake = Fake::new();
    fake.get().playing = Some(true);
    let yaml = format!(
        "global:\n  encoders: {{1: {{driver: fake, target: main, label: MUSIC}}}}\n  \
         transport: {{play: {{driver: fake, target: Spotify, command: playpause}}}}\n{}",
        banks("")
    );
    let (b, _) = bridge(&yaml, &fake);
    let s = shot(&yaml, &fake, &b);
    let knobs: Vec<(u32, &str, Option<f64>)> = s.knobs.iter().map(|k| (k.fader, k.label.as_str(), k.value)).collect();
    assert_eq!(knobs, [(1, "MUSIC", Some(0.5))]);
    assert_eq!(s.player.as_deref(), Some("Spotify"));
    assert_eq!(s.playing, Some(true));
    assert_eq!(s.transport, ["play"]);
}

#[test]
fn a_fader_moved_on_the_surface_is_a_change_with_its_place_and_value() {
    let fake = Fake::new();
    let (mut b, _) = bridge(&profile(), &fake);
    b.fader(0, 0.51);
    b.drain();
    assert_eq!(
        b.take_changes(),
        [Change { place: "rig · FADER 1".into(), label: "MAIN".into(), reading: Reading::Level(0.51) }]
    );
    assert!(b.take_changes().is_empty());
}

#[test]
fn a_held_fader_is_no_change() {
    let fake = Fake::new();
    let (mut b, _) = bridge(&profile(), &fake);
    b.fader(0, 0.9); // main sits at 0.5: held
    b.drain();
    assert!(b.take_changes().is_empty());
}

#[test]
fn a_knob_turned_is_a_change_with_the_value_it_reached() {
    let fake = Fake::new();
    let yaml = format!("global:\n  encoders: {{1: {{driver: fake, target: main, label: MUSIC}}}}\n{}", banks(""));
    let (mut b, _) = bridge(&yaml, &fake);
    b.encoder(0, 2);
    b.drain();
    let changes = b.take_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].place.as_str(), changes[0].label.as_str()), ("KNOB 1", "MUSIC"));
    assert!(matches!(changes[0].reading, Reading::Level(v) if (v - (0.5 + 2.0 / 64.0)).abs() < 1e-9));
}

#[test]
fn mute_solo_bank_and_scene_are_changes() {
    let fake = Fake::new();
    let (mut b, _) = bridge(&profile(), &fake);
    b.on_midi(&note_on(p::MUTE));
    b.on_midi(&note_on(p::SOLO + 4));
    b.on_midi(&note_on(p::REC + 1));
    b.on_midi(&note_on(p::BANK_RIGHT));
    let readings: Vec<(String, String, Reading)> =
        b.take_changes().into_iter().map(|c| (c.place, c.label, c.reading)).collect();
    assert_eq!(
        readings,
        [
            ("rig · MUTE 1".into(), "MAIN".into(), Reading::On(true)),
            ("rig · SOLO 5".into(), "G1".into(), Reading::On(true)),
            ("SCENE".into(), "TWO".into(), Reading::Picked),
            ("BANK".into(), "mac".into(), Reading::Picked),
        ]
    );
}

#[test]
fn the_panel_moves_a_fader_and_the_surface_has_to_take_over_again() {
    let fake = Fake::new();
    let (mut b, _) = bridge(&profile(), &fake);
    b.fader(0, 0.51);
    b.drain();
    b.apply(Command::Fader(1, 0.9));
    assert_eq!(fake.value("main"), 0.9);
    b.fader(0, 0.2); // the physical fader is far from the new value now
    b.drain();
    assert_eq!(fake.value("main"), 0.9);
}

#[test]
fn the_panel_mutes_solos_and_pages() {
    let fake = Fake::new();
    let (mut b, _) = bridge(&profile(), &fake);
    b.apply(Command::Mute(1));
    assert_eq!(fake.value("main/mute"), 1.0);
    b.apply(Command::Solo(5));
    assert_eq!(b.soloed, Some(5));
    b.apply(Command::Bank(1));
    assert_eq!(b.base().name, "mac");
    b.apply(Command::Bank(9)); // out of range: nothing
    assert_eq!(b.base().name, "mac");
}

#[test]
fn the_panel_loads_a_scene_and_runs_the_transport() {
    let fake = Fake::new();
    fake.get().commands = true;
    let yaml = "global:\n  transport: {play: {driver: fake, target: Spotify, command: playpause}}\n\
                banks:\n  - {name: HD 8, driver: fake, faders: {1: {driver: fake, target: main}}}\n";
    let (mut b, _) = bridge(yaml, &fake);
    b.apply(Command::Scene(1));
    assert_eq!(fake.get().loaded.as_deref(), Some("TWO"));
    b.apply(Command::Transport("play".into()));
    assert_eq!(fake.get().ran, [("Spotify".to_string(), "playpause".to_string())]);
}

#[test]
fn the_panel_sets_a_knob() {
    let fake = Fake::new();
    let yaml = format!("global:\n  encoders: {{1: {{driver: fake, target: phones, label: MUSIC}}}}\n{}", banks(""));
    let (mut b, _) = bridge(&yaml, &fake);
    b.apply(Command::Knob(1, 0.7));
    assert_eq!(fake.value("phones"), 0.7);
}

#[test]
fn the_snapshot_shows_the_switches_of_the_device_as_it_reads_them() {
    let fake = Fake::new();
    fake.get().switches = &[("Bypass", "bypass")];
    fake.set("bypass", 1.0);
    let (b, _) = bridge(SCENES_PROFILE, &fake);
    let s = shot(SCENES_PROFILE, &fake, &b);
    assert_eq!(s.switches, [Switch { label: "Bypass".into(), on: Some(true) }]);
}

#[test]
fn a_switch_the_panel_flips_is_toggled_on_the_device_and_is_a_change() {
    let fake = Fake::new();
    fake.get().switches = &[("Bypass", "bypass")];
    fake.set("bypass", 0.0);
    let (mut b, _) = bridge(SCENES_PROFILE, &fake);
    b.apply(Command::Switch(0));
    assert_eq!(fake.value("bypass"), 1.0);
    assert_eq!(b.take_changes(), [Change { place: "HD 8".into(), label: "Bypass".into(), reading: Reading::On(true) }]);
}

#[test]
fn a_switch_the_device_refuses_is_a_log_line_and_nothing_else() {
    let fake = Fake::new();
    fake.get().switches = &[("Bypass", "bypass")];
    fake.get().refuse_toggle = Some("bypass".into());
    let (mut b, lines) = bridge(SCENES_PROFILE, &fake);
    b.apply(Command::Switch(0));
    b.apply(Command::Switch(5)); // no such switch
    assert!(b.take_changes().is_empty());
    assert!(logged(&lines).iter().any(|l| l.contains("!! fake Bypass")));
}

#[test]
fn a_fader_whose_target_the_device_does_not_have_now_is_not_shown() {
    let fake = Fake::new();
    fake.get().absent = vec!["phones".into()];
    let yaml = profile();
    let (b, _) = bridge(&yaml, &fake);
    let s = shot(&yaml, &fake, &b);
    let shown: Vec<u32> = s.strips.iter().map(|st| st.fader).collect();
    assert_eq!(shown, [1, 5, 6]);
}

#[test]
fn scene_names_read_in_the_background_do_not_hold_up_the_snapshot() {
    use mackie_control::view::{snapshot_with, SceneNames};
    use std::sync::Arc;
    let fake = Fake::new();
    let (b, _) = bridge(SCENES_PROFILE, &fake);
    let profile = parse_str(SCENES_PROFILE).unwrap();
    let maker = fake.clone();
    let mut names = SceneNames::background(Arc::new(move || factory(&maker)));
    let mut drivers = HashMap::new();
    let mut f = factory(&fake);
    let first = snapshot_with(&profile, &b.facts(), &mut drivers, &mut f, &mut names);
    assert!(first.scenes.is_empty());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let s = snapshot_with(&profile, &b.facts(), &mut drivers, &mut f, &mut names);
        if !s.scenes.is_empty() {
            assert_eq!(s.scenes, ["ONE", "TWO"]);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the names never came in");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
