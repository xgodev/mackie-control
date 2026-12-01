//! Responsibility: the windows and the menu bar icon on the main thread, and the thread that reads the gear.
//!
//! The panel reads the gear only while it is open, on a thread of its own, so nothing here ever waits on a
//! driver. Commands from the panel are gathered and sent every [`TICK`], a drag as its last value.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mackie_ui_hud::Hud;
use mackie_ui_panel::{Panel, StripData, SwitchData};
use mackie_view::{Change, Command, Snapshot};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::winit::event_loop::EventLoop;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, SharedString, VecModel};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::screens::{self, Screen};
use crate::shown::{coalesce, HudText, Player};

/// How often the main thread looks at what came in.
const TICK: Duration = Duration::from_millis(30);
/// How often an open panel reads the gear again.
const REFRESH: Duration = Duration::from_millis(500);
/// How long the HUD stays before it fades, and how long the fade takes.
const HUD_HOLD: Duration = Duration::from_millis(1500);
const HUD_FADE: Duration = Duration::from_millis(450);
/// A click on the icon right after the panel lost focus is the click that closed it.
const REOPEN_GUARD: Duration = Duration::from_millis(300);
/// Gap between the HUD and the screen's top-right corner, in logical pixels.
const HUD_MARGIN: f64 = 16.0;
const MENU_BAR: f64 = 30.0;

/// Builds the function that reads the gear. It runs on the reader thread, where the drivers live.
pub type Reader = Box<dyn FnOnce() -> Box<dyn FnMut() -> Snapshot> + Send>;

/// What ties the windows to the bridge.
pub struct Link {
    pub reader: Reader,
    pub changes: Receiver<Change>,
    pub commands: Sender<Command>,
    /// The profile editor behind the gear button; None hides the button.
    pub edit: Option<crate::editing::EditLink>,
}

/// Run the menu bar icon, the panel and the HUD until the process ends. Call it from the main thread.
pub fn run(link: Link) -> Result<(), String> {
    select_backend()?;
    let panel = Panel::new().map_err(|e| e.to_string())?;
    let hud = Hud::new().map_err(|e| e.to_string())?;

    let open = Arc::new(AtomicBool::new(false));
    let (refresh, refreshed) = channel::<()>();
    let (snapshots, snapshot) = channel::<Snapshot>();
    spawn_reader(link.reader, open.clone(), refreshed, snapshots);

    let pending: Rc<RefCell<Vec<Command>>> = Rc::default();
    wire_panel(&panel, &pending);
    // Kept alive for the life of the loop.
    let _editor = match link.edit {
        Some(edit) => {
            let reopen = edit.reopen;
            let (editor, open_editor) = crate::editing::editor(edit)?;
            let open_editor = Rc::new(open_editor);
            if reopen {
                let shown = editor.as_weak();
                let open_editor = open_editor.clone();
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(e) = shown.upgrade() {
                        open_editor(&e);
                    }
                });
            }
            panel.set_can_edit(true);
            let weak = panel.as_weak();
            let shown = editor.as_weak();
            let open = open.clone();
            panel.on_edit(move || {
                if let Some(p) = weak.upgrade() {
                    let _ = p.hide();
                    open.store(false, Ordering::Relaxed);
                }
                if let Some(e) = shown.upgrade() {
                    open_editor(&e);
                }
            });
            Some(editor)
        }
        None => None,
    };
    let closed_at: Rc<RefCell<Option<Instant>>> = Rc::default();
    {
        let open = open.clone();
        let closed_at = closed_at.clone();
        panel.window().on_winit_window_event(move |window, event| {
            if let WindowEvent::Focused(focused) = event {
                eprintln!("panel: focused {focused}");
            }
            if let WindowEvent::Focused(false) = event {
                let _ = window.hide();
                open.store(false, Ordering::Relaxed);
                *closed_at.borrow_mut() = Some(Instant::now());
            }
            EventResult::Propagate
        });
    }

    let (clicks, clicked) = channel::<TrayIconEvent>();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = clicks.send(event);
    }));
    // The icon has to be made once the event loop runs.
    let tray: Rc<RefCell<Option<TrayIcon>>> = Rc::default();
    {
        let tray = tray.clone();
        slint::Timer::single_shot(Duration::ZERO, move || match make_tray() {
            Ok(icon) => *tray.borrow_mut() = Some(icon),
            Err(e) => eprintln!("menu bar icon: {e}"),
        });
    }

    let hud_since: Rc<RefCell<Option<Instant>>> = Rc::default();
    let timer = slint::Timer::default();
    {
        let panel = panel.as_weak();
        let hud = hud.as_weak();
        timer.start(slint::TimerMode::Repeated, TICK, move || {
            let (Some(panel), Some(hud)) = (panel.upgrade(), hud.upgrade()) else { return };
            for event in clicked.try_iter() {
                if let TrayIconEvent::Click { button, button_state, rect, .. } = &event {
                    eprintln!("menu bar icon: {button:?} {button_state:?} at {rect:?}");
                }
                if let TrayIconEvent::Click {
                    rect,
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    let just_closed = closed_at.borrow().is_some_and(|t| t.elapsed() < REOPEN_GUARD);
                    if open.load(Ordering::Relaxed) {
                        let _ = panel.hide();
                        open.store(false, Ordering::Relaxed);
                    } else if !just_closed {
                        show_panel(&panel, rect);
                        open.store(true, Ordering::Relaxed);
                        let _ = refresh.send(());
                    }
                }
            }
            if let Some(last) = link.changes.try_iter().last() {
                // The open panel already shows the change: the HUD is for when it is closed.
                if open.load(Ordering::Relaxed) {
                    let _ = refresh.send(());
                } else {
                    show_hud(&hud, &HudText::of(&last));
                    *hud_since.borrow_mut() = Some(Instant::now());
                }
            }
            fade_hud(&hud, &hud_since);
            if let Some(s) = snapshot.try_iter().last() {
                fill_panel(&panel, &s);
            }
            let sent = std::mem::take(&mut *pending.borrow_mut());
            if !sent.is_empty() {
                for command in coalesce(sent) {
                    let _ = link.commands.send(command);
                }
                let _ = refresh.send(());
            }
        });
    }
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())?;
    drop(tray);
    Ok(())
}

/// No Dock icon, and windows that do not take focus unless asked.
fn select_backend() -> Result<(), String> {
    let mut builder = EventLoop::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use slint::winit_030::winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_event_loop_builder(builder)
        .with_winit_window_attributes_hook(|a| a.with_active(false).with_transparent(true))
        .select()
        .map_err(|e| e.to_string())
}

fn spawn_reader(reader: Reader, open: Arc<AtomicBool>, refreshed: Receiver<()>, snapshots: Sender<Snapshot>) {
    std::thread::spawn(move || {
        let mut read = reader();
        // One read before the panel is ever opened: shown empty, the first panel after a start came up
        // 120 px tall and stayed that way, with nothing to click (2026-11-30, log).
        if snapshots.send(read()).is_err() {
            return;
        }
        loop {
            match refreshed.recv_timeout(REFRESH) {
                Ok(()) => {
                    // A burst of requests is one read.
                    while refreshed.try_recv().is_ok() {}
                }
                Err(RecvTimeoutError::Timeout) if open.load(Ordering::Relaxed) => {}
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if snapshots.send(read()).is_err() {
                return;
            }
        }
    });
}

fn wire_panel(panel: &Panel, pending: &Rc<RefCell<Vec<Command>>>) {
    let push = |pending: &Rc<RefCell<Vec<Command>>>| {
        let pending = pending.clone();
        move |c: Command| pending.borrow_mut().push(c)
    };
    let send = push(pending);
    panel.on_pick_bank(move |i| send(Command::Bank(i as usize)));
    let send = push(pending);
    panel.on_pick_scene(move |i| send(Command::Scene(i as usize)));
    let send = push(pending);
    panel.on_flip_switch(move |i| send(Command::Switch(i as usize)));
    let send = push(pending);
    panel.on_fader_moved(move |n, v| send(Command::Fader(n as u32, v as f64)));
    let send = push(pending);
    panel.on_mute(move |n| send(Command::Mute(n as u32)));
    let send = push(pending);
    panel.on_solo(move |n| send(Command::Solo(n as u32)));
    let send = push(pending);
    panel.on_transport(move |kind| send(Command::Transport(kind.to_string())));
    let send = push(pending);
    let knob = panel.as_weak();
    panel.on_knob_moved(move |v| {
        let n = knob.upgrade().map(|p| p.get_knob_number()).unwrap_or(1);
        send(Command::Knob(n as u32, v as f64))
    });
    let weak = panel.as_weak();
    panel.on_dismiss(move || {
        if let Some(p) = weak.upgrade() {
            let _ = p.hide();
        }
    });
}

/// Rows that changed are rewritten in place: a new model would rebuild every fader on screen and drop the
/// one the mouse is dragging.
fn sync<T: Clone + PartialEq + 'static>(current: ModelRc<T>, rows: Vec<T>) -> Option<ModelRc<T>> {
    if let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() {
        if model.row_count() == rows.len() {
            for (i, row) in rows.into_iter().enumerate() {
                if model.row_data(i).as_ref() != Some(&row) {
                    model.set_row_data(i, row);
                }
            }
            return None;
        }
    }
    Some(ModelRc::new(VecModel::from(rows)))
}

fn fill_panel(panel: &Panel, s: &Snapshot) {
    let names = |v: &[String]| v.iter().map(SharedString::from).collect::<Vec<_>>();
    if let Some(m) = sync(panel.get_banks(), names(&s.banks)) {
        panel.set_banks(m);
    }
    panel.set_bank(s.bank as i32);
    if let Some(m) = sync(panel.get_scenes(), names(&s.scenes)) {
        panel.set_scenes(m);
    }
    panel.set_scene(s.scene.map(|i| i as i32).unwrap_or(-1));
    let switches: Vec<SwitchData> = s
        .switches
        .iter()
        .map(|sw| SwitchData { label: sw.label.as_str().into(), on: sw.on == Some(true), known: sw.on.is_some() })
        .collect();
    if let Some(m) = sync(panel.get_switches(), switches) {
        panel.set_switches(m);
    }
    let strips: Vec<StripData> = s
        .strips
        .iter()
        .map(|st| StripData {
            fader: st.fader as i32,
            label: st.label.as_str().into(),
            value: st.value.unwrap_or(0.0) as f32,
            known: st.value.is_some(),
            muted: st.muted,
            soloed: st.soloed,
        })
        .collect();
    if let Some(m) = sync(panel.get_strips(), strips) {
        panel.set_strips(m);
    }
    let player = Player::of(s);
    panel.set_player(player.name.into());
    panel.set_playing(player.playing);
    panel.set_has_rewind(player.rewind);
    panel.set_has_play(player.play);
    panel.set_has_forward(player.forward);
    panel.set_has_knob(player.knob.is_some());
    if let Some(k) = player.knob {
        panel.set_knob_number(k.fader as i32);
        panel.set_knob_label(k.label.into());
        panel.set_knob_value(k.value.unwrap_or(0.0) as f32);
        panel.set_knob_known(k.value.is_some());
    }
}

/// Every screen in points, with its scale.
fn screens_of(w: &slint::winit_030::winit::window::Window) -> Vec<(Screen, f64)> {
    w.available_monitors()
        .map(|m| {
            let (p, z, s) = (m.position(), m.size(), m.scale_factor());
            let screen = Screen {
                x: p.x as f64 / s,
                y: p.y as f64 / s,
                width: z.width as f64 / s,
                height: z.height as f64 / s,
            };
            (screen, s)
        })
        .collect()
}

/// The screen under the mouse pointer: the one João is using (see [`crate::screens`]).
fn active(screens: &[(Screen, f64)]) -> Option<usize> {
    let (x, y) = screens::pointer()?;
    let list: Vec<Screen> = screens.iter().map(|(s, _)| *s).collect();
    screens::under(&list, x, y)
}

/// Under the icon of the screen the pointer is on, placed before it is shown.
///
/// Shown first and moved after, the window opened on whichever screen it was last on, was measured at that
/// screen's scale, and then landed across two screens of different scale: macOS sent scale changes back
/// and forth and the main thread spun on them, the panel stuck empty (measured 2026-11-28, `sample`).
fn show_panel(panel: &Panel, icon: tray_icon::Rect) {
    let window = panel.window();
    let width = window.size().width as f64 / window.scale_factor() as f64;
    // In points, not pixels: winit turns a physical position into points at the scale of the screen the
    // window is on NOW. Last shown on the 4K screen (scale 1), 1920 px meant 1920 pt -- past the edge of
    // the 1800 pt built-in screen -- and the panel straddled both and spun again (2026-11-30, `sample`).
    let placed = window
        .with_winit_window(|w| {
            let screens = screens_of(w);
            // The icon's own screen, found in the physical pixels the icon is reported in.
            let (icon_screen, icon_scale) = *screens.iter().find(|(s, scale)| {
                s.contains(icon.position.x / scale, icon.position.y / scale)
            })?;
            let target = active(&screens).map(|i| screens[i].0).unwrap_or(icon_screen);
            let centre = (icon.position.x + icon.size.width as f64 / 2.0) / icon_scale;
            let x = screens::panel_x(&icon_screen, centre, &target, width, 8.0);
            let below = (icon.position.y + icon.size.height as f64) / icon_scale - icon_screen.y + 2.0;
            Some((x, target.y + below, target))
        })
        .flatten();
    if let Some((x, y, _)) = placed {
        window.set_position(LogicalPosition::new(x as f32, y as f32));
    }
    let _ = panel.show();
    window.with_winit_window(|w| w.focus_window());
    let size = window.size();
    eprintln!(
        "panel: shown at {placed:?}, {}x{}, pointer {:?}, visible {}",
        size.width,
        size.height,
        screens::pointer(),
        window.is_visible()
    );
}

fn show_hud(hud: &Hud, text: &HudText) {
    hud.set_where(text.place.as_str().into());
    hud.set_what(text.what.as_str().into());
    hud.set_name(text.name.as_str().into());
    hud.set_reading(text.reading.as_str().into());
    hud.set_unit(text.unit.as_str().into());
    hud.set_has_level(text.level.is_some());
    hud.set_level(text.level.unwrap_or(0.0) as f32);
    hud.set_visible_now(true);
    // Placed before it is shown (once the window exists) and again after, for the very first show.
    place_hud(hud);
    let _ = hud.show();
    place_hud(hud);
}

/// Top-right corner of the screen the pointer is on, in points (see [`show_panel`] for why points).
fn place_hud(hud: &Hud) {
    let width = hud.window().size().width as f64 / hud.window().scale_factor() as f64;
    hud.window().with_winit_window(|w| {
        let _ = w.set_cursor_hittest(false);
        let screens = screens_of(w);
        let Some(i) = active(&screens).or_else(|| (!screens.is_empty()).then_some(0)) else { return };
        let screen = screens[i].0;
        let x = screen.right() - width - HUD_MARGIN;
        let y = screen.y + MENU_BAR + HUD_MARGIN;
        w.set_outer_position(slint::winit_030::winit::dpi::LogicalPosition::new(x, y));
    });
}

fn fade_hud(hud: &Hud, since: &Rc<RefCell<Option<Instant>>>) {
    let Some(t) = *since.borrow() else { return };
    let elapsed = t.elapsed();
    if elapsed > HUD_HOLD + HUD_FADE {
        let _ = hud.hide();
        *since.borrow_mut() = None;
    } else if elapsed > HUD_HOLD {
        hud.set_visible_now(false);
    }
}

fn make_tray() -> Result<TrayIcon, String> {
    let icon = tray_icon::Icon::from_rgba(crate::icon::rgba(), crate::icon::SIZE, crate::icon::SIZE)
        .map_err(|e| e.to_string())?;
    TrayIconBuilder::new()
        .with_icon(icon)
        .with_icon_as_template(true)
        .with_tooltip("mackie-control")
        .build()
        .map_err(|e| e.to_string())
}
