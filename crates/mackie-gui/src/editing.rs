//! Responsibility: the profile editor window -- what it shows of the draft, and each edit back into it.
//!
//! The draft lives here, on the main thread. Typing changes only the draft and the row that names it; the
//! window is refilled when the selection moves, so a field is never rewritten under the cursor.

use std::cell::RefCell;
use std::rc::Rc;

use mackie_ui_editor::{Editor, KeyRow, SlotTab};
use mackie_view::draft::{Draft, Field, Slot};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

/// Writes the draft to the profile. On success it does not come back: the process restarts on the new one.
pub type Save = Box<dyn Fn(&Draft) -> Result<(), String>>;

/// What ties the editor to the profile on disk.
pub struct EditLink {
    pub draft: Draft,
    pub save: Save,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Bank,
    Knobs,
    Transport,
}

struct State {
    draft: Draft,
    saved: Draft,
    section: Section,
    bank: usize,
    slot: usize,
}

impl State {
    fn slot(&mut self) -> Option<&mut Slot> {
        match self.section {
            Section::Bank => self.draft.fader(self.bank, self.slot),
            Section::Knobs => self.draft.knobs.get_mut(self.slot),
            Section::Transport => None,
        }
    }

    fn slots(&self) -> &[Slot] {
        match self.section {
            Section::Bank => self.draft.banks.get(self.bank).map(|b| b.faders.as_slice()).unwrap_or_default(),
            Section::Knobs => &self.draft.knobs,
            Section::Transport => &[],
        }
    }

    fn driver_index(&self, name: &str) -> i32 {
        self.draft.drivers.iter().position(|d| d == name).map(|i| i as i32).unwrap_or(-1)
    }
}

fn tab(s: &Slot) -> SlotTab {
    let label = if s.label.is_empty() { &s.target } else { &s.label };
    SlotTab { label: label.as_str().into(), used: !s.is_empty() }
}

fn strings(v: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(v.into_iter().map(SharedString::from).collect::<Vec<_>>()))
}

/// Everything the window shows, from the state.
fn fill(editor: &Editor, st: &State) {
    editor.set_section(
        match st.section {
            Section::Bank => "bank",
            Section::Knobs => "knobs",
            Section::Transport => "transport",
        }
        .into(),
    );
    editor.set_banks(strings(st.draft.banks.iter().map(|b| b.name.clone())));
    editor.set_bank(st.bank as i32);
    editor.set_drivers(strings(st.draft.titles.clone()));
    if let Some(b) = st.draft.banks.get(st.bank) {
        editor.set_bank_name(b.name.as_str().into());
        editor.set_bank_driver(st.driver_index(&b.driver));
    }
    editor.set_tabs(ModelRc::new(VecModel::from(st.slots().iter().map(tab).collect::<Vec<_>>())));
    editor.set_slot(st.slot as i32);
    let s = st.slots().get(st.slot).cloned().unwrap_or_default();
    editor.set_label(s.label.as_str().into());
    editor.set_driver(st.driver_index(&s.driver));
    editor.set_target(s.target.as_str().into());
    editor.set_mute(s.mute.as_str().into());
    editor.set_output(s.group != "in");
    let keys: Vec<KeyRow> = st
        .draft
        .transport
        .iter()
        .map(|k| KeyRow {
            kind: k.kind.as_str().into(),
            driver: st.driver_index(&k.driver),
            target: k.target.as_str().into(),
            command: k.command.as_str().into(),
        })
        .collect();
    editor.set_keys(ModelRc::new(VecModel::from(keys)));
    editor.set_dirty(st.draft != st.saved);
    editor.set_problem(SharedString::new());
}

/// The tab of the slot being edited, rewritten in place.
fn retab(editor: &Editor, st: &State) {
    let tabs = editor.get_tabs();
    if let Some(s) = st.slots().get(st.slot) {
        tabs.set_row_data(st.slot, tab(s));
    }
    editor.set_dirty(st.draft != st.saved);
}

/// Builds the editor window and wires every edit. Show it with [`open`].
pub fn editor(link: EditLink) -> Result<(Editor, impl Fn(&Editor)), String> {
    let editor = Editor::new().map_err(|e| e.to_string())?;
    let st = Rc::new(RefCell::new(State {
        saved: link.draft.clone(),
        draft: link.draft,
        section: Section::Bank,
        bank: 0,
        slot: 0,
    }));
    let save = Rc::new(link.save);

    // Each handler gets the state and a weak handle; `refill` redraws everything after a move.
    macro_rules! on {
        ($set:ident, |$st:ident, $ed:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let st = st.clone();
            let weak = editor.as_weak();
            editor.$set(move |$($arg: $ty),*| {
                let Some($ed) = weak.upgrade() else { return };
                let $st = &mut *st.borrow_mut();
                $body
            });
        }};
    }

    on!(on_pick_bank, |st, ed, i: i32| {
        st.section = Section::Bank;
        st.bank = i.max(0) as usize;
        st.slot = 0;
        fill(&ed, st);
    });
    on!(on_add_bank, |st, ed| {
        st.bank = st.draft.add_bank();
        st.section = Section::Bank;
        st.slot = 0;
        fill(&ed, st);
    });
    on!(on_remove_bank, |st, ed| {
        st.bank = st.draft.remove_bank(st.bank);
        st.slot = 0;
        fill(&ed, st);
    });
    on!(on_pick_section, |st, ed, s: SharedString| {
        st.section = if s == "knobs" { Section::Knobs } else { Section::Transport };
        st.slot = 0;
        fill(&ed, st);
    });
    on!(on_rename_bank, |st, ed, name: SharedString| {
        if let Some(b) = st.draft.banks.get_mut(st.bank) {
            b.name = name.to_string();
            ed.get_banks().set_row_data(st.bank, name);
        }
        ed.set_dirty(st.draft != st.saved);
    });
    on!(on_pick_bank_driver, |st, ed, i: i32| {
        let name = st.draft.drivers.get(i as usize).cloned().unwrap_or_default();
        if let Some(b) = st.draft.banks.get_mut(st.bank) {
            b.driver = name;
        }
        fill(&ed, st);
    });
    on!(on_pick_slot, |st, ed, i: i32| {
        st.slot = i.max(0) as usize;
        fill(&ed, st);
    });
    on!(on_set_field, |st, ed, field: SharedString, value: SharedString| {
        let Some(field) = Field::named(&field) else { return };
        if let Some(s) = st.slot() {
            s.set(field, &value);
        }
        if field == Field::Group {
            ed.set_output(value != "in");
        }
        retab(&ed, st);
    });
    on!(on_pick_driver, |st, ed, i: i32| {
        let name = st.draft.drivers.get(i as usize).cloned().unwrap_or_default();
        if let Some(s) = st.slot() {
            s.set(Field::Driver, &name);
        }
        fill(&ed, st);
    });
    on!(on_clear_slot, |st, ed| {
        if let Some(s) = st.slot() {
            *s = Slot::default();
        }
        fill(&ed, st);
    });
    on!(on_pick_key_driver, |st, ed, row: i32, i: i32| {
        let name = st.draft.drivers.get(i as usize).cloned().unwrap_or_default();
        if let Some(k) = st.draft.transport.get_mut(row as usize) {
            k.driver = name;
        }
        fill(&ed, st);
    });
    on!(on_set_key, |st, ed, row: i32, field: SharedString, value: SharedString| {
        if let Some(k) = st.draft.transport.get_mut(row as usize) {
            match field.as_str() {
                "target" => k.target = value.to_string(),
                "command" => k.command = value.to_string(),
                _ => {}
            }
        }
        ed.set_dirty(st.draft != st.saved);
    });
    on!(on_revert, |st, ed| {
        st.draft = st.saved.clone();
        st.bank = st.bank.min(st.draft.banks.len().saturating_sub(1));
        fill(&ed, st);
    });
    {
        let st = st.clone();
        let weak = editor.as_weak();
        editor.on_save(move || {
            let Some(ed) = weak.upgrade() else { return };
            let draft = st.borrow().draft.clone();
            if let Err(e) = save(&draft) {
                ed.set_problem(e.into());
            }
        });
    }
    let weak = editor.as_weak();
    editor.on_dismiss(move || {
        if let Some(ed) = weak.upgrade() {
            let _ = ed.hide();
        }
    });

    let opener = move |ed: &Editor| {
        fill(ed, &st.borrow());
        let _ = ed.show();
        ed.window().with_winit_window(|w| w.focus_window());
    };
    Ok((editor, opener))
}
