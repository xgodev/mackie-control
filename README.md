# mackie-control

A **Mackie Control surface** — faders, encoders and buttons — driving gear that
has nothing to do with Mackie: an audio interface, the system volume, a player.
The surface speaks a standard protocol; a **profile** says what each fader and
button touches; one **driver** per device does the writing.

```
surface (Mackie)  ->  Bridge  ->  driver  ->  gear
```

Built because a PreSonus **Quantum HD 8 does not receive MIDI**: a sweep of CC,
pitch bend and notes on both of its CoreMIDI ports changed none of its 1419
parameters (measured 2026-09-20). A MIDI fader can never reach it directly — the
computer has to translate.

<p align="center">
  <img src="docs/screenshots/panel.png" width="440" alt="The menu bar panel: banks as tabs, the scene, faders with mute and solo, and the player">
</p>

**Site:** <https://xgodev.github.io/mackie-control/>

## The surface

<img src="docs/screenshots/smc-mixer.jpg" width="440" alt="M-VAVE SMC-Mixer">

Built and measured on the **M-VAVE SMC-Mixer** (photo: M-VAVE): eight faders, eight
endless knobs, M/S/R per channel and a transport row, over USB or Bluetooth.
Any Mackie Control surface works.
Buy the SMC-Mixer on **[Mercado Livre](https://meli.la/32tZ3nU)**,
**[Amazon](https://www.amazon.com.br/dp/B0D9NQHRCR?tag=mackiecontrol-20)** or
**[AliExpress](https://s.click.aliexpress.com/e/_c3V9lBk1)** — affiliate links: a purchase
through it supports this project at no extra cost to you.

## Install

### The app

1. Download `Mackie-<version>.dmg` from the [latest release](https://github.com/xgodev/mackie-control/releases/latest)
   and drag **Mackie** onto **Applications**.
2. The app is not notarized yet, so let macOS open it once:
   ```bash
   xattr -dr com.apple.quarantine /Applications/Mackie.app
   ```
3. Open **Mackie**. It has no window: the icon shows up in the menu bar, and the bridge runs as a
   LaunchAgent that starts at login. The first time, a starter profile is written to
   `~/Library/Application Support/mackie-control/profile.yaml`; an agent already running a profile
   keeps it.

Building the `.dmg` yourself: `scripts/make-dmg.sh` (writes `dist/Mackie-<version>.dmg`).

### From source

```bash
cargo install --locked --git https://github.com/xgodev/mackie-control mackie-control
```

The binary is `mackie`, in `~/.cargo/bin`. Cargo reinstalls from the latest
commit, so after a fix the same command plus a restart is the whole chain:

```bash
cargo install --locked --force --git https://github.com/xgodev/mackie-control mackie-control
mackie service restart
```

## The menu bar

| | |
|---|---|
| <img src="docs/screenshots/hud.png" width="320" alt="HUD"> | **HUD** — touch a fader or knob and the top right of the screen says which bank, which channel and the value, then fades out. |
| <img src="docs/screenshots/editor.png" width="320" alt="Profile editor"> | **Profile editor** — the gear in the panel edits banks, what each fader drives, knobs and transport; Save writes the YAML. |

The screenshots are rendered headless from sample data: `scripts/screenshots.sh`
(`docs/screenshots/demo/*.slint`).

## Use

```bash
mackie ports                         # MIDI ports visible right now
mackie surfaces                      # surfaces this program knows
mackie watch 30                      # print what the surface sends, decoded
mackie devices my-rig.yaml           # the devices and the scenes each can load
mackie bridge my-rig.yaml            # run the bridge
```

## The profile

```yaml
surface: smc-mixer

global:                 # always in reach, whichever bank is selected
  encoders:
    1: {driver: app, target: Spotify, label: Spotify}   # endless knob: no takeover
  transport:
    play: {driver: app, target: Spotify, command: playpause}

banks:
  - name: HD 8
    faders:
      1: {driver: hd8, target: global/mainOutVolume, label: MAIN,    group: out, mute: global/mute}
      2: {driver: hd8, target: aux/ch10/volume,      label: FRFR,    group: out, mute: aux/ch10/mute}
      3: {driver: hd8, target: global/phones1_volume, label: PHONES 1, group: out}
      5: {driver: hd8, target: line/ch1/volume,      label: GUITAR 1, group: in,  mute: line/ch1/mute}
    buttons: {rec: scene, select: bank}
  - name: Mac
    faders:
      1: {driver: mac, label: System volume}
      2: {driver: app, target: Spotify, label: Spotify}
```

A different rig is a different file. Nothing about a rig goes into the code.

## What each field does

| Field | Effect |
|---|---|
| `driver` | who writes: `hd8`, `mac`, `app`, `mk300`, `ampero2` |
| `target` | whatever that driver understands (a mixer path, an app name) |
| `label` | the name that shows up in the log |
| `group` | `in` or `out` — **solo only acts inside the group** |
| `mute` | the device's own mute parameter; without one, M zeroes the value and gives it back |
| `range` | `[low, high]` in 0..1 — the fader's whole travel stays inside it (a preamp reaching +75 dB is a blown take) |
| `takeover` | `false` waives the takeover for that destination |

◀ / ▶ pages the current device's scenes and loads each on the press. Neither
arrow pair wraps. The lamp under the knob shows which row of eight you
are on; **R** is the device's column and **S** the scene's — only whatever just
changed.

Faders jump to a position, so they wait for **takeover**: a fader starts writing
only once it crosses the value already in the gear. Encoders are endless knobs —
they nudge, so they need none of that.

| Block | What it holds |
|---|---|
| `banks:` | the list of devices; ▲ / ▼ or Channel ◀ / ▶ moves between them, any number |
| `scenes:` | which scenes of that device, in which order; left out, the device's own list |
| `default:` | which of the driver's own banks this is (`IN`, `OUT`); left out on a bank with no faders, all of them |
| `global:` | faders, encoders and transport that work in **every** bank (a global fader wins over the bank's) |
| `positions: true` | send fader values back, so the surface blinks a channel until its fader matches (off by default) |

## The skill, as a plugin

Configuring a device is judgement, not typing: which parameter a fader should
touch, and how to prove it does anything. That is packaged as a Claude Code
plugin, so it works without cloning this repo:

```
/plugin marketplace add xgodev/mackie-control
/plugin install mackie-control@mackie-control
```

It teaches the loop the bugs here came from skipping — read the rig's own
notes, prove the target moves, prove it moves the thing on the label, hand
borrowed state back — and lives in [`skills/configuring-devices`](skills/configuring-devices/SKILL.md).

Editing the manifest: `claude plugin validate ./` must pass, and in
`.claude-plugin/plugin.json` `repository` is a plain URL string — the object
form (`{"type": "git", "url": ...}`) is refused at install time (2026-09-22).
The skill must stay under `skills/`, which is where the plugin looks for it.

## Documentation

- [`docs/index.html`](docs/index.html) — the site, served by GitHub Pages from `docs/`
- [`docs/bridge.md`](docs/bridge.md) — the bridge, the drivers, the profile, the feedback
- [`docs/smc-mixer.md`](docs/smc-mixer.md) — the M-VAVE SMC-Mixer, as measured
- [`docs/protocol.md`](docs/protocol.md) — Mackie Control as this repo uses it
- [`docs/adding-a-surface.md`](docs/adding-a-surface.md) — mapping a new controller
- [`docs/adding-a-driver.md`](docs/adding-a-driver.md) — controlling new gear

## Tests

```bash
cargo test --workspace
```

No hardware: drivers and surfaces go in by injection.
