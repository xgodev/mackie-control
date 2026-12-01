# mackie-control

## Every change is committed AND pushed
Any change here ends with `git commit` + `git push` to `origin/main` in the same
turn. João installs this with `cargo install --git https://github.com/xgodev/mackie-control`;
an unpushed commit does not exist for him or for his other sessions. Run
`cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`
and check the exit codes before committing.

## What this repo is — and is not
It is the **surface** (Mackie) and the **bridge**. It is not a repo about one
piece of gear, and **nobody's rig belongs in the code**: fader destinations,
channel names and mixer paths live in the user's **YAML profile**, outside this
repo.
**Why:** this bridge was born inside João's rig repo with `line/ch1/volume`
hardcoded in the middle of it, and on 2026-09-21 it had to move house twice
because of that.

## Protocol is measured, never remembered
Notes, CCs and device behaviour land here **measured**, with the date, and the
measurement goes into `docs/`. A manufacturer's manual is a starting point, not
proof — the SMC-Mixer, for one, does not answer the Mackie Device Query, which
no manual mentions.

## A failing driver brings nothing down
A parameter the device refuses becomes `Unsupported` plus a line in the log, and
the rest of the operation continues. On 2026-09-21 one refused write
(`line/ch20/mute`) aborted a whole solo halfway through, leaving the mixer in a
broken state and the button unable to undo it.

## Tests run without hardware, and without the real home
Drivers and clients go in by injection (`Hd8::with(client, ...)`), and the profile is
data. No test in this repo may require a device to be plugged in.
Nor may a test write outside a temp dir: tests that reach the state file point
`XDG_STATE_HOME` at a `tempfile` dir first, because on 2026-09-22 a test
written without that left `~/.local/state/mackie-control/ignored.json`
in João's home.

## Nothing slow on the MIDI thread
The thread reading the surface never waits on a driver: reads happen only
when their value is sent, encoder detents are summed and applied on the drain,
and anything polled (transport lamps) is asked once per target, once a second,
off the MIDI thread. A single 117 ms AppleScript call per fader made the
Spotify bank feel a second late (2026-09-22, `docs/bridge.md`).
A driver that talks to another app over the network reads it from a mirror a
thread of its own keeps fresh, and writes from a writer thread: a cache with
a network fallback still waits out the timeout when that app hangs (the JoVee
bank froze the surface that way on 2026-11-30, "continua travando").

## When João names a physical thing, light it — do not argue the name
The indicator lamp took a dozen rounds on 2026-09-22 because "the LED under
the knob", "M", "R" and "the row" were argued as words while each fix was
pushed on a guess. What ended it: stop the bridge, light **one** lamp at a time
with a number, and ask which number is the one he means (answer: the knob lamp
is the fader-position lamp, reachable only by Pitch Bend). Do that first,
before changing code, and never with the bridge running — it clears the lamps.

## Every delivery ships a release with the .dmg
After the push and the service restart, bump `version` in the root `Cargo.toml`
(minor for a feature, patch for a fix), run `scripts/make-dmg.sh`, tag `vX.Y.Z`
and `gh release create vX.Y.Z dist/Mackie-X.Y.Z.dmg` with a short note of what
changed. Done = João has the release link.
**Why:** (2026-11-29) "nao esquece de sempre entregar a release.. entregar o dmg".

## Reading a device needs no go-ahead
A read-only measurement (dump a patch, list names, ask the current preset) runs
without asking, with the bridge still up. Only writes to the gear, and stopping
the bridge, wait for João. (2026-11-29: asked before reading the Ampero's
patch: "resolve logo porra e para de fazer pergunta imbecil".)

## Stop the bridge only with João's go-ahead
A `pkill -f "mackie bridge"` for a measurement also kills the one he just
started in his terminal (it happened twice on 2026-09-22). Say it will stop,
and tell him the command to bring it back when done.

## Language
Code, comments, docs and log messages are in **English**. João reads Portuguese
in chat, not in a public repo.

## Answers are short
Four lines is the ceiling for an answer in chat; a decision question is one
line of fact plus one line per option. Findings, measurements and reasoning go
into `docs/`, never into the reply. João stops reading long answers, so a long
answer buries the one line that mattered (2026-09-22: "seja simples na
resposta, nao vou ler um texto do tamanho de um livro").

## A bank is one subject
Outputs in one bank, guitars in another, the computer in a third. Eight faders
of mixed subjects on one screen is what makes a profile unreadable, and paging
is a keypress.

**L and R are two faders when the gear has two parameters** — do not decide for
the user that a pair should be linked (2026-09-22: "eu quero poder controlar L
e R separadamente"). On the HD 8 there is no such pair to split: MAIN and both
headphone outs have one volume parameter each, and an aux send is a whole
stereo bus (`aux/ch(4+k)` is the ADAT k/k+1 pair, so `aux/ch10` is all of ADAT
11/12). Splitting L and R there has to happen further down the chain.

That last fact came from reading `quantum-hd8/docs/` **after** telling João his
FRFR fader was moving one side of a pair, which was wrong: `aux/ch9` is the ADAT
9/10 bus, a different destination. The rig's own repos answer these questions —
read them before making a claim about his rig, not after.

## After every push, update João's machine and restart the service
The bridge runs as a LaunchAgent (`mackie service install PROFILE`), not in a
terminal. A pushed change is not live until it is installed and the service
restarted, so every push here is followed by:
`CARGO_TARGET_DIR="/Volumes/MACBOOK EXTERNO/workspaces/.cache/cargo-target-mackie" cargo install -q --locked --force --path crates/mackie-control && ~/.cargo/bin/mackie service restart`,
then `~/.cargo/bin/mackie service status` and a look at `~/Library/Logs/mackie-control.log`.
The LaunchAgent runs `~/.cargo/bin/mackie` (the Python version was retired on
2026-10-27).
**A clean `cargo install` is not proof.** On 2026-11-01 it exited 0, registered
the new commit, and copied a stale binary from that target dir, so the service
restarted on old code. Check the date of `~/.cargo/bin/mackie` and the running
behaviour; if the date did not move, `cargo clean --release -p mackie-control`
in that target dir and install again.
(2026-09-23: "qdo a gente alterar alguma coisa aqui, vc precisa atualizar a
app na minha maquina e reiniciar o servico".)

- JoVee libraries (ruler, stem, theme, pedal drivers, tuner-core...) are declared with `branch = "main"`, never
  `rev`, `tag` or a version, and every build takes the tip of their `main`: `scripts/follow-branches.sh` moves
  Cargo.lock first (`scripts/update-libs.sh` before a build), and the commit carries
  the moved lock. **Why:** a Jam beta shipped a ruler four commits behind its `main`; the owner: "entre as
  dependencias do jovee nao pode ter trava por versao, sempre tem que ser a ultima versao da main".

## The site and README show the hardware and how to buy it
`docs/index.html` and `README.md` carry a photo of the surface (the M-VAVE photo,
credited) and a buy link with João's affiliate tag (Mercado Livre `https://meli.la/32tZ3nU`,
account FARIAJOOPAULO62; Amazon.com.br tag `mackiecontrol-20`; AliExpress Portals link `https://s.click.aliexpress.com/e/_c3V9lBk1`), marked `rel="sponsored"` and disclosed as an affiliate link.
Supported gear added to the site gets the same photo + affiliate link.
**Why:** (2026-11-28) the first site shipped with screenshots only: "vc nao colocou nem a
foto do mixer… precisamos colocar um link para comprar e precisamos ser afiliado".

## OpenRig is now JoVee
OpenRig does not exist any more: the app is **JoVee** (`xgodev/jovee`). Anything João
sees (screens, mockups, docs, log lines) says JoVee; `openrig` survives only as an
old driver/file name in the code until it is renamed.
**Why:** (2026-11-28) the GUI mockup showed an "OpenRig" tab: "openrig nao existe
mais.. ja disse".

## JoVee is reached over gRPC, never MCP
The JoVee driver talks to `jovee.v1.Jovee` over gRPC (port 4124 + 10 per app;
`Read { mixer_state }`, `Dispatch` of the untagged command JSON such as
`{"SetMixerFader": {...}}`). MCP is JoVee's door for AI agents, not for
connecting systems: no driver here may use it.
**Why:** (2026-11-30) the driver shipped on MCP: "MCP é para IA e nao para
conectar sistemas", "a gente tem o grpc".
