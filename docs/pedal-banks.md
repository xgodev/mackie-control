# Pedal banks: the blocks of the loaded preset (issue #7)

`mk300` and `ampero2` each ship two **live** banks (`live: blocks 1` and
`live: blocks 2`), built from what the pedal has loaded, the way the JoVee bank
is built from the open project. Approved by João on 2026-11-28.

| control | does |
|---|---|
| fader n | the level of the n-th block of the chain (its `Level`, `Output`, `Volume`, `VOL` or `Mix` parameter, the first found; on the Ampero, else its first parameter) |
| fader label | the block's model name (catalog of each driver; an MK-300 user import shows its import name) |
| M n | block n on/off (the mute lamp is lit while the block is **off**) |
| S n | selects block n: the eight knobs become its parameters, in catalog order, and S n lights. With none picked, the knobs turn the first block: on a pedal bank they always belong to the pedal, never to a global knob (2026-11-29) |
| ◀ ▶ | previous/next preset or patch (unchanged) |
| BANK ◀ ▶ | page 2 of the same bank: blocks 9 and up, and the preset/patch volume on fader 8. No tab of its own in the panel; ▲ ▼ step to the next bank and skip it (2026-11-29) |
| R n | Ampero: scene n of the patch (R1–R5). MK-300 (no scenes): loads preset n |

Blocks with more than eight parameters reach only the first eight from the
knobs.

## Ampero II Stage

- Chain order: the 12-byte table at image offset 176, `order[position] = slot`
  (pedal-drivers `crates/hotone/ampero2/docs/protocol.md`, found 2026-09-22,
  proven with a photo of the screen). Empty slots (code `FF FF FF FF`) are left
  out.
- The image of the current patch is the edit buffer (pedal-drivers `cli.rs`,
  `block`). It is read again only when another patch is loaded; which patch and
  which scene are on is asked at most once a second. An edit made on the pedal
  itself shows after the next patch load.
- Parameter values in the image are display units: in the fixture
  `patch_a57_1_midi_cc56.bin` a delay Time reads 500 in its 20..4000 range and
  an AMP knob 58.0 in 0..100. The fader maps the catalog's DisplayMin..DisplayMax
  onto its travel. Enum (type 2) and switch (type 3) parameters move one step per
  knob detent; continuous ones 1/64 of their range.
- **Edits only on scene 1.** On scenes 2–5 firmware V1.7.0 halts with
  "SceneNum == SCENE_1, PresetInterface.c:2279" (seen twice on 2026-09-28,
  pedal-drivers `SCENE1_ONLY`). The driver asks the pedal for its scene before
  every write (parameter, block power, patch volume) and refuses it off scene 1
  with `Unsupported` and a log line. Reading and R1–R5 work on every scene.
- Block on/off writes the whole power bitmap of scene 1 with the one slot
  flipped, the way the CLI's `block` does.

## MK-300

- 11 fixed blocks (WAH FX GATE DS AMP CAB EQ MOD DLY REV VOL) in the order of
  the chain table at preset offset 0x20; page 1 has eight, page 2 three plus the
  preset volume.
- The edit buffer is read at most once a second and patched in place after our
  own writes.
- **Knob ranges are not measured.** Nothing in pedal-drivers lists them (its
  docs say "0–100 for most knobs; Speed ×10; delay Time in ms; EQ/gate
  thresholds in dB, negative"). So a block's fader maps 0..100 onto its travel,
  and a knob moves **one raw unit per detent** (a delay Time moves 1 ms) — safe
  whatever the range is. A block with no level knob (EQ) has a fader that does
  nothing.
