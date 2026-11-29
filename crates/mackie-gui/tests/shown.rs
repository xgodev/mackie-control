use mackie_gui::shown::{coalesce, HudText, Player};
use mackie_view::{Change, Command, Reading, Snapshot, Strip};

fn change(place: &str, label: &str, reading: Reading) -> Change {
    Change { place: place.into(), label: label.into(), reading }
}

#[test]
fn a_fader_change_shows_its_bank_its_fader_and_a_percentage() {
    let hud = HudText::of(&change("UC · FADER 2", "Phones 1", Reading::Level(0.554)));
    assert_eq!(
        hud,
        HudText {
            place: "UC".into(),
            what: "FADER 2".into(),
            name: "Phones 1".into(),
            reading: "55".into(),
            unit: "%".into(),
            level: Some(0.554),
        }
    );
}

#[test]
fn a_toggle_shows_on_or_off_without_a_bar() {
    let hud = HudText::of(&change("UC · MUTE 3", "FRFR", Reading::On(true)));
    assert_eq!((hud.reading.as_str(), hud.unit.as_str(), hud.level), ("ON", "", None));
    assert_eq!(HudText::of(&change("UC · SOLO 3", "FRFR", Reading::On(false))).reading, "OFF");
}

#[test]
fn a_pick_shows_only_where_and_the_name() {
    let hud = HudText::of(&change("SCENE", "Live", Reading::Picked));
    assert_eq!(
        (hud.place.as_str(), hud.what.as_str(), hud.name.as_str(), hud.reading.as_str()),
        ("SCENE", "", "Live", "")
    );
}

#[test]
fn a_level_outside_the_travel_is_held_to_it() {
    assert_eq!(HudText::of(&change("KNOB 1", "Volume", Reading::Level(1.4))).reading, "100");
}

#[test]
fn a_drag_reaches_the_bridge_as_its_last_value_and_keeps_the_order_of_the_rest() {
    let sent = vec![
        Command::Fader(1, 0.1),
        Command::Mute(2),
        Command::Fader(1, 0.2),
        Command::Knob(1, 0.5),
        Command::Fader(2, 0.3),
        Command::Knob(1, 0.6),
        Command::Mute(2),
    ];
    assert_eq!(
        coalesce(sent),
        vec![Command::Mute(2), Command::Fader(1, 0.2), Command::Fader(2, 0.3), Command::Knob(1, 0.6), Command::Mute(2)]
    );
}

#[test]
fn the_player_row_shows_only_the_bound_buttons_and_the_first_knob() {
    let knob = Strip { fader: 1, label: "Volume".into(), value: Some(0.4), muted: false, soloed: false };
    let snapshot = Snapshot {
        transport: vec!["play".into(), "forward".into()],
        player: Some("Spotify".into()),
        playing: Some(true),
        knobs: vec![knob.clone()],
        ..Snapshot::default()
    };
    assert_eq!(
        Player::of(&snapshot),
        Player { name: "Spotify".into(), playing: true, rewind: false, play: true, forward: true, knob: Some(knob) }
    );
    assert_eq!(Player::of(&Snapshot::default()), Player::default());
}
