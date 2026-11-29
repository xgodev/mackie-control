use mackie_view::draft::{Draft, DraftBank, Field, Slot};

#[test]
fn a_new_bank_gets_a_name_no_other_bank_has() {
    let mut d = Draft { banks: vec![DraftBank::new("BANK 2")], ..Draft::default() };
    let i = d.add_bank();
    assert_eq!((i, d.banks[i].name.as_str(), d.banks[i].faders.len()), (1, "BANK 3", 8));
}

#[test]
fn the_last_bank_cannot_be_removed() {
    let mut d = Draft { banks: vec![DraftBank::new("A"), DraftBank::new("B")], ..Draft::default() };
    assert_eq!(d.remove_bank(1), 0);
    assert_eq!(d.remove_bank(0), 0);
    assert_eq!(d.banks.len(), 1);
}

#[test]
fn giving_an_empty_slot_a_device_makes_it_an_output() {
    let mut s = Slot::default();
    s.set(Field::Driver, "hd8");
    assert_eq!((s.driver.as_str(), s.group.as_str()), ("hd8", "out"));
    assert_eq!(Field::named("mute"), Some(Field::Mute));
}

fn with_spotify() -> Draft {
    use mackie_view::draft::{Key, KEYS};
    let key = |kind: &str, command: &str| Key {
        kind: kind.into(),
        driver: if command.is_empty() { String::new() } else { "app".into() },
        target: if command.is_empty() { String::new() } else { "Spotify".into() },
        command: command.into(),
    };
    let commands = ["playpause", "pause", "next track", "previous track", ""];
    let mut knob =
        Slot { label: "Volume do Spotify".into(), driver: "app".into(), target: "Spotify".into(), ..Slot::default() };
    knob.group = "out".into();
    Draft {
        transport: KEYS.iter().zip(commands).map(|(k, c)| key(k, c)).collect(),
        knobs: vec![knob, Slot { driver: "hd8".into(), target: "line/ch1/volume".into(), ..Slot::default() }],
        ..Draft::default()
    }
}

#[test]
fn picking_a_player_moves_every_key_and_its_volume_knob() {
    let mut d = with_spotify();
    assert_eq!(d.player(), Some(1));
    d.set_player(2);
    assert_eq!(d.player(), Some(2));
    assert!(d.transport[..4].iter().all(|k| k.driver == "app" && k.target == "Music"));
    assert_eq!((d.knobs[0].target.as_str(), d.knobs[0].label.as_str()), ("Music", "Apple Music"));
    assert_eq!(d.knobs[1].target, "line/ch1/volume");
}

#[test]
fn no_player_leaves_no_key_and_no_player_knob() {
    let mut d = with_spotify();
    d.set_player(0);
    assert_eq!(d.player(), Some(0));
    assert!(d.transport.iter().all(|k| k.driver.is_empty()));
    assert!(d.knobs[0].is_empty());
    assert_eq!(d.knobs[1].driver, "hd8");
}

#[test]
fn any_player_is_the_media_keys_without_stop() {
    let mut d = with_spotify();
    d.set_player(3);
    assert_eq!(d.player(), Some(3));
    let bound: Vec<_> = d.transport.iter().filter(|k| !k.driver.is_empty()).map(|k| k.kind.as_str()).collect();
    assert_eq!(bound, ["play", "forward", "rewind"]);
    assert!(d.knobs[0].is_empty());
}
