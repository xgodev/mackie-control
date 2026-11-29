use mackie_control::editor::{apply, backup_of, draft, save, to_yaml};
use mackie_control::profile::parse_str;
use mackie_view::draft::Field;

const PROFILE: &str = r#"
global:
  encoders:
    1: {driver: app, target: Spotify, label: Volume do Spotify}
  transport:
    stop:    {driver: app, target: Spotify, command: pause}
    play:    {driver: app, target: Spotify, command: playpause}
banks:
  - name: UC
    driver: hd8
    scenes: [MIXER-ON, LIVE]
    faders:
      1: {driver: hd8, target: global/mainOutVolume, label: MAIN, group: out, mute: global/mute}
      2: {driver: hd8, target: line/ch1/preampgain, label: "GTR: 1", group: in, range: [0.1, 0.6]}
    buttons:
      rec: scene
  - {driver: openrig}
  - name: Mac
    faders:
      1: {driver: app, target: Spotify, label: Spotify, group: out, takeover: false}
      2: {driver: mac, label: Volume do Mac, group: out, takeover: false}
"#;

#[test]
fn an_untouched_draft_writes_back_the_same_profile() {
    let p = parse_str(PROFILE).unwrap();
    let again = parse_str(&to_yaml(&apply(&draft(&p), &p))).unwrap();
    assert_eq!(again, p);
}

#[test]
fn a_nameless_device_bank_shows_its_device_name_and_stays_nameless() {
    let p = parse_str(PROFILE).unwrap();
    let d = draft(&p);
    assert_eq!(d.banks[1].name, "JoVee");
    assert!(to_yaml(&apply(&d, &p)).contains("  - {driver: openrig}\n"));
}

#[test]
fn an_edited_fader_keeps_what_the_editor_does_not_show() {
    let p = parse_str(PROFILE).unwrap();
    let mut d = draft(&p);
    let s = d.fader(0, 1).unwrap();
    s.set(Field::Label, "GUITAR");
    s.set(Field::Target, "line/ch2/preampgain");
    let q = parse_str(&to_yaml(&apply(&d, &p))).unwrap();
    let f = &q.banks[0].faders[&2];
    assert_eq!(
        (f.label.as_str(), f.target(), f.group.as_str(), f.range),
        ("GUITAR", "line/ch2/preampgain", "in", (0.1, 0.6))
    );
    assert_eq!(q.banks[0].scenes, ["MIXER-ON", "LIVE"]);
    assert_eq!(q.banks[0].buttons["rec"], "scene");
    assert!(!q.banks[2].faders[&1].takeover);
}

#[test]
fn a_cleared_slot_leaves_the_profile() {
    let p = parse_str(PROFILE).unwrap();
    let mut d = draft(&p);
    d.fader(0, 0).unwrap().set(Field::Driver, "");
    d.knobs[0].set(Field::Driver, "");
    let q = parse_str(&to_yaml(&apply(&d, &p))).unwrap();
    assert!(!q.banks[0].faders.contains_key(&1));
    assert!(q.globals.encoders.is_empty());
}

#[test]
fn a_new_bank_and_a_new_key_are_written() {
    let p = parse_str(PROFILE).unwrap();
    let mut d = draft(&p);
    let b = d.add_bank();
    d.banks[b].name = "PEDALS".into();
    let s = d.fader(b, 0).unwrap();
    s.set(Field::Driver, "mk300");
    s.set(Field::Target, "volume");
    let k = d.key("forward").unwrap();
    k.driver = "app".into();
    k.target = "Spotify".into();
    k.command = "next track".into();
    let q = parse_str(&to_yaml(&apply(&d, &p))).unwrap();
    assert_eq!(q.banks[3].name, "PEDALS");
    assert_eq!((q.banks[3].faders[&1].driver.as_str(), q.banks[3].faders[&1].group.as_str()), ("mk300", "out"));
    assert_eq!(q.globals.transport.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["stop", "play", "forward"]);
}

#[test]
fn a_removed_bank_takes_its_faders_with_it() {
    let p = parse_str(PROFILE).unwrap();
    let mut d = draft(&p);
    assert_eq!(d.remove_bank(0), 0);
    let q = parse_str(&to_yaml(&apply(&d, &p))).unwrap();
    assert_eq!(q.banks.len(), 2);
    assert_eq!(q.banks[1].name, "Mac");
    assert!(!q.banks[1].faders[&2].takeover);
}

#[test]
fn saving_keeps_the_hand_written_file_once_as_bak() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rig.yaml");
    std::fs::write(&path, format!("# mine\n{PROFILE}")).unwrap();
    let p = parse_str(PROFILE).unwrap();
    let mut d = draft(&p);
    d.banks[0].name = "HD 8".into();
    save(path.to_str().unwrap(), &d).unwrap();
    d.banks[0].name = "HD8".into();
    save(path.to_str().unwrap(), &d).unwrap();
    assert!(std::fs::read_to_string(backup_of(&path)).unwrap().starts_with("# mine"));
    assert_eq!(parse_str(&std::fs::read_to_string(&path).unwrap()).unwrap().banks[0].name, "HD8");
}
