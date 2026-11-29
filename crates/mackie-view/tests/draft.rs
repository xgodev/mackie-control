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
