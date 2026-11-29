# GUI

`mackie bridge PROFILE --gui` runs the bridge on a thread of its own and, on the main thread, a menu bar
icon, the panel it opens and the HUD. The LaunchAgent (`mackie service install`) runs it with `--gui`.

## Crates

- `mackie-view`: the data the bridge and the windows hand each other (`Snapshot`, `Change`, `Command`).
- `mackie-ui-panel`, `mackie-ui-hud`: only the generated code of `ui/panel.slint` and `ui/hud.slint`.
- `mackie-gui`: the icon, the windows, and `shown` (what the windows show, tested without a window).
- `mackie-control::gui`: ties the bridge to the windows.

## Threads

- The bridge publishes `Facts` every tick and pushes a `Change` for every move of the surface; it applies
  the panel's `Command`s between MIDI reads.
- The panel reads the gear (`view::snapshot`) on a reader thread with drivers of its own, only while it is
  open: every 0.5 s and right after a command or a change.
- The main thread looks every 30 ms at clicks, changes and snapshots, and sends the panel's commands with a
  drag reduced to its last value.

## Profile editor

The gear button in the panel opens `ui/editor.slint`: banks (add, rename, remove, which device), the eight
faders of each (name, device, parameter, mute parameter, in/out group), and, for every bank, the eight
knobs and the transport keys. It edits the profile **as written**, not as expanded, so a device bank like
`{driver: openrig}` stays one line; what the editor does not show (ranges, takeover, a bank's scenes and
buttons, `positions`) is carried over untouched (`crates/mackie-control/src/editor.rs`).

Save checks that the new profile loads, keeps the hand-written file once as `PROFILE.bak` (the editor
writes no comments back), writes the YAML, and re-executes the same command in place, so the bridge and
the windows start over on the new profile under the same pid launchd watches.

## Look

The Neon theme is copied into `ui/theme.slint` from the JoVee theme kit; nothing here depends on JoVee.
Values are shown as a percentage of the fader's travel, 0-100: there is no dB mapping in the drivers.

## Slint version

Slint is held at `~1.18` (and `vtable` at 0.5.0): 1.19 needs rustc 1.95, and this machine builds with 1.94.
