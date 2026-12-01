use mackie_gui::screens::{panel_x, under, Screen};

// The rig measured 2026-11-30: built-in at 1800x1167 pt, two 4K screens at 1920x1080 pt to its sides.
const BUILT_IN: Screen = Screen { x: 0.0, y: 0.0, width: 1800.0, height: 1167.0 };
const LEFT: Screen = Screen { x: -1920.0, y: 0.0, width: 1920.0, height: 1080.0 };
const RIGHT: Screen = Screen { x: 1800.0, y: 0.0, width: 1920.0, height: 1080.0 };

#[test]
fn the_pointer_picks_the_screen_it_is_on() {
    let screens = [BUILT_IN, LEFT, RIGHT];
    assert_eq!(under(&screens, 100.0, 100.0), Some(0));
    assert_eq!(under(&screens, -10.0, 500.0), Some(1));
    assert_eq!(under(&screens, 1800.0, 0.0), Some(2));
    assert_eq!(under(&screens, 9000.0, 0.0), None);
}

#[test]
fn the_panel_sits_under_the_icon_of_the_pointer_screen() {
    // Icon centred 597 pt from the built-in's right edge: 597 pt from the right of the other screen too.
    let x = panel_x(&BUILT_IN, 1203.0, &LEFT, 520.0, 8.0);
    assert_eq!(x, LEFT.right() - 597.0 - 260.0);
}

#[test]
fn the_panel_stays_wholly_on_its_screen() {
    let wide = panel_x(&BUILT_IN, 1203.0, &RIGHT, 1910.0, 8.0);
    assert_eq!(wide, RIGHT.x + 8.0);
    let near_edge = panel_x(&BUILT_IN, 1790.0, &LEFT, 520.0, 8.0);
    assert_eq!(near_edge, LEFT.right() - 520.0 - 8.0);
}
