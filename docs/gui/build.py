#!/usr/bin/env python3
"""Responsibility: writes mockup.html, the GUI mockup drawn with the JoVee theme kit in its three looks."""
from pathlib import Path

LOOKS = [("", "Classic"), ("t-neon", "Neon"), ("t-rack", "Rack")]

ICONS = {
    "faders": '<path d="M5 3v18M12 3v18M19 3v18" opacity=".45"/><rect x="2.5" y="13" width="5" height="3.5" rx="1" fill="currentColor"/><rect x="9.5" y="6" width="5" height="3.5" rx="1" fill="currentColor"/><rect x="16.5" y="10" width="5" height="3.5" rx="1" fill="currentColor"/>',
    "gear": '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>',
    "plus": '<path d="M12 5v14M5 12h14"/>',
    "x": '<path d="M6 6l12 12M18 6 6 18"/>',
    "chev": '<path d="m6 9 6 6 6-6"/>',
    "mute": '<path d="M11 5 6 9H2v6h4l5 4z"/><path d="m22 9-6 6M16 9l6 6"/>',
    "solo": '<path d="M3 18v-6a9 9 0 0 1 18 0v6"/><path d="M21 19a2 2 0 0 1-2 2h-1v-6h3zM3 19a2 2 0 0 0 2 2h1v-6H3z"/>',
    "prev": '<path d="M19 20 9 12l10-8z" fill="currentColor"/><path d="M5 19V5"/>',
    "next": '<path d="m5 4 10 8-10 8z" fill="currentColor"/><path d="M19 5v14"/>',
    "pause": '<path d="M7 4h3v16H7zM14 4h3v16h-3z" fill="currentColor" stroke="none"/>',
    "save": '<path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z"/><path d="M17 21v-8H7v8M7 3v5h8"/>',
    "undo": '<path d="M3 7v6h6"/><path d="M21 17a9 9 0 0 0-15-6.7L3 13"/>',
    "learn": '<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="4"/><circle cx="12" cy="12" r="1" fill="currentColor"/>',
}


def ic(name, cls="ic"):
    return (f'<span class="{cls}"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" '
            f'stroke-linecap="round" stroke-linejoin="round">{ICONS[name]}</svg></span>')


def menubar(app, open_icon, lit=False):
    return (f'<div class="mb"><b>{app}</b><span>File</span><span>Edit</span><span>View</span><span class="sp"></span>'
            f'<span class="mbi{" open" if open_icon else ""}{" lit" if lit else ""}">{ic("faders")}</span>'
            f'<span>Sat 28 Nov 21:14</span></div>')


STRIPS = [("MAIN", 78, "-4.0", False), ("FRFR", 62, "-12.0", False), ("SYN 5050", 70, "-8.0", True),
          ("FONE 1", 55, "-16.0", False), ("FONE 2", 40, "-24.0", False)]


def fader(pct, active):
    ticks = "".join(f'<i class="tick{" z" if t == 25 else ""}" style="top:{t}%"></i><i class="tick r{" z" if t == 25 else ""}" style="top:{t}%"></i>'
                    for t in (0, 25, 50, 75, 100))
    return (f'<div class="fader" style="height:190px"><span class="tr"></span>{ticks}'
            f'<span class="fill" style="height:{pct}%"></span><span class="cap2" style="top:{100 - pct}%"></span></div>')


def panel(look):
    strips = "".join(
        f'<div class="strip{" muted" if m else ""}{" act" if n == "FRFR" else ""}"><span class="lbl">{n}</span>{fader(p, n == "FRFR")}'
        f'<span class="val">{v}</span><div class="ms"><span class="gh xs ring{" bad" if m else ""}">{ic("mute")}</span>'
        f'<span class="gh xs ring">{ic("solo")}</span></div></div>' for n, p, v, m in STRIPS)
    return f'''
<div class="pop win {look}">
  <div class="hdr pophdr">
    <div class="tabs"><span class="tab on">UC</span><span class="tab">OpenRig</span><span class="tab">Mac</span></div>
    <span class="sp"></span><span class="dot" style="--c:var(--ok)"></span>
    <span class="gh">{ic("gear")}</span>
  </div>
  <div class="scn">
    <span class="cap-l">HD 8 scene</span>
    <span class="pill sel"><span class="t">MIXER-ON</span>{ic("chev", "ic chev")}</span>
    <span class="ib sm out">{ic("plus")}</span>
  </div>
  <div class="strips">{strips}</div>
  <div class="glob">
    <div class="np"><b>Little Wing</b><span>Stevie Ray Vaughan · Spotify</span></div>
    <span class="ib sm out">{ic("prev")}</span><span class="ib pri">{ic("pause")}</span><span class="ib sm out">{ic("next")}</span>
    <div class="vk"><svg viewBox="0 0 48 48"><circle cx="24" cy="24" r="19" class="trk"/><circle cx="24" cy="24" r="19" class="arc" stroke-dasharray="76 120" transform="rotate(-90 24 24)"/></svg><span class="val">64</span></div>
  </div>
</div>'''


def hud(look):
    return f'''
<div class="hudw {look}">
  <div class="lcd hud">
    <div class="hh"><span class="lbl" style="color:var(--accent)">UC</span><span class="lbl">Fader 2</span></div>
    <div class="hr"><span class="hn">FRFR</span><span class="big">-12.0<small> dB</small></span></div>
    <div class="hsl"><span class="f" style="width:62%"></span></div>
  </div>
</div>'''


def save_dialog(look):
    return f'''
<div class="{look}" style="position:relative">
  {panel(look)}
  <div class="scrim" style="inset:0;border-radius:14px">
    <div class="dlg" style="width:460px">
      <div class="dlg-h"><h2>Save scene</h2><span class="sp"></span><span class="gh">{ic("x")}</span></div>
      <div class="dlg-b">
        <div class="field"><span class="cap-l">Name</span><span class="pill focus"><span class="t">SHOW-SABADO</span></span></div>
      </div>
      <div class="dlg-f"><span class="ib pri">{ic("save")}</span></div>
    </div>
  </div>
</div>'''


SLOTS = [("1", "MAIN"), ("2", "FRFR"), ("3", "SYN 5050"), ("4", "FONE 1"), ("5", "FONE 2"), ("6", ""), ("7", ""), ("8", "")]


def editor(look):
    slots = "".join(
        f'<div class="slot{" on" if n == "2" else ""}{" free" if not l else ""}"><span class="mono sn">{n}</span>'
        f'<span class="sl">{l or ic("plus")}</span></div>' for n, l in SLOTS)
    return f'''
<div class="edw win {look}">
  <div class="titlebar"><i class="r"></i><i class="y"></i><i class="g"></i><span>mackie-control</span></div>
  <div class="hdr"><span class="hic">{ic("faders")}</span><h1>Profile</h1><span class="sp"></span>
    <span class="gh lit">{ic("learn")}</span><span class="gh">{ic("x")}</span></div>
  <div class="set">
    <div class="snav">
      <div class="grp">Banks</div>
      <div class="it on">UC</div><div class="it">OpenRig</div><div class="it">Mac</div>
      <div class="it">{ic("plus")}</div>
      <div class="grp">Every bank</div>
      <div class="it">Knobs</div><div class="it">Transport</div>
    </div>
    <div class="sbody">
      <div class="st-h"><h2>UC</h2><span class="tag">Quantum HD 8</span></div>
      <div class="slots">{slots}</div>
      <div class="form">
        <div class="field"><span class="cap-l">Name</span><span class="pill"><span class="t">FRFR</span></span></div>
        <div class="field"><span class="cap-l">Device</span><span class="pill"><span class="t">Quantum HD 8</span>{ic("chev", "ic chev")}</span></div>
        <div class="field"><span class="cap-l">Controls</span><span class="pill"><span class="t mono">aux/ch10/volume</span>{ic("chev", "ic chev")}</span></div>
        <div class="field"><span class="cap-l">Mute</span><span class="pill"><span class="t mono">aux/ch10/mute</span>{ic("chev", "ic chev")}</span></div>
        <div class="field"><span class="cap-l">Group</span><span class="seg"><b>In</b><b class="on">Out</b></span></div>
        <div class="field"><span class="cap-l">Now</span><span class="lcd now"><span class="mono">-12.0 dB</span></span></div>
      </div>
    </div>
  </div>
  <div class="sfoot"><span class="ib out">{ic("undo")}</span><span class="ib pri">{ic("save")}</span></div>
</div>'''


CSS = """
@font-face { font-family: Barlow; font-weight: 400; src: url(kit/fonts/Barlow-Regular.ttf); }
@font-face { font-family: Barlow; font-weight: 500; src: url(kit/fonts/Barlow-Medium.ttf); }
@font-face { font-family: Barlow; font-weight: 600; src: url(kit/fonts/Barlow-SemiBold.ttf); }
@font-face { font-family: Barlow; font-weight: 700; src: url(kit/fonts/Barlow-Bold.ttf); }
@font-face { font-family: "Bebas Neue"; src: url(kit/fonts/BebasNeue-Regular.ttf); }
@font-face { font-family: "JetBrains Mono"; src: url(kit/fonts/JetBrainsMono-Medium.ttf); }
body { padding: 32px; background: #050506; }
h3.sec { font: 22px/1 "Bebas Neue"; letter-spacing: 1.4px; color: #6f747d; margin: 28px 0 12px; }
.looks { display: flex; gap: 24px; align-items: flex-start; }
.desk { width: 620px; border-radius: 10px; overflow: hidden; background: radial-gradient(900px 600px at 30% 90%, #26203a, #121218 60%, #0a0a0e); position: relative; }
.desk .look { position: absolute; left: 14px; bottom: 10px; font: 600 14px Barlow; letter-spacing: 1.6px; text-transform: uppercase; color: #6f747d; }
.mb { height: 28px; background: rgba(24,24,30,.8); display: flex; align-items: center; gap: 18px; padding: 0 14px; font: 500 13px -apple-system, Barlow; color: #e6e7eb; }
.mb .sp { flex: 1; }
.mbi { width: 30px; height: 22px; border-radius: 5px; display: grid; place-items: center; color: #fff; }
.mbi .ic { width: 18px; height: 18px; } .mbi.open { background: rgba(255,255,255,.2); } .mbi.lit { color: var(--accent); }
.dropzone { padding: 6px 14px 40px; display: flex; justify-content: flex-end; }

/* popover */
.pop { width: 520px; border-radius: 14px; box-shadow: 0 0 0 1px #000, 0 24px 60px rgba(0,0,0,.6); }
.pophdr { padding: 0 8px 0 20px; gap: 14px; }
.scn { display: flex; align-items: center; gap: 12px; padding: 16px 20px; border-bottom: 1px solid var(--line-soft); }
.scn .pill { flex: 1; }
.strips { display: flex; justify-content: space-between; padding: 20px 20px 16px; border-bottom: 1px solid var(--line-soft); }
.strip { display: flex; flex-direction: column; align-items: center; gap: 12px; width: 84px; }
.strip.muted .fill { background: var(--ink-4) !important; }
.strip.act .val { color: var(--accent); }
.ms { display: flex; gap: 6px; }
.gh.bad { color: var(--bad) !important; filter: none !important; box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--bad) 60%, transparent); }
.glob { display: flex; align-items: center; gap: 10px; padding: 16px 20px; }
.np { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.np b { font-size: 18px; font-weight: 600; } .np span { font-size: 18px; color: var(--ink-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.vk { width: 48px; height: 48px; position: relative; margin-left: 6px; }
.vk svg { width: 48px; height: 48px; } .vk .trk { fill: none; stroke: var(--kn-track); stroke-width: 3; }
.vk .arc { fill: none; stroke: var(--accent); stroke-width: 2; stroke-linecap: round; }
.vk .val { position: absolute; inset: 0; display: grid; place-items: center; font-size: 13px; }

/* HUD */
.hudw { padding: 0; }
.hud { width: 380px; padding: 16px 20px 20px; display: flex; flex-direction: column; gap: 6px; box-shadow: 0 0 0 1px #000, 0 20px 50px rgba(0,0,0,.6) !important; }
.hh { display: flex; gap: 10px; }
.hr { display: flex; align-items: baseline; justify-content: space-between; }
.hn { font-size: 26px; font-weight: 700; }
.hud .big { font-size: 56px; } .hud .big small { font-size: 26px; }
.hud .hsl { flex: none; margin-top: 4px; }

/* editor */
.edw { width: 1280px; height: 660px; border-radius: 10px; box-shadow: 0 0 0 1px #000, 0 30px 80px rgba(0,0,0,.6); }
.edw .set { height: calc(100% - 28px - 61px - 64px); }
.slots { display: grid; grid-template-columns: repeat(8, 1fr); border-top: 1px solid var(--line-soft); border-bottom: 1px solid var(--line-soft); }
.slot { height: 76px; display: flex; flex-direction: column; justify-content: center; align-items: center; gap: 6px; border-right: 1px solid var(--line-soft); position: relative; }
.slot:last-child { border-right: 0; }
.slot .sn { font-size: 14px; color: var(--ink-3); }
.slot .sl { font-size: 18px; font-weight: 600; color: var(--ink); }
.slot.free .sl { color: var(--ink-4); }
.slot.on { background: rgba(var(--acc-rgb),.08); }
.slot.on::after { content: ""; position: absolute; left: 0; right: 0; bottom: -1px; height: 2px; background: var(--accent); }
.slot.on .sn { color: var(--accent); }
.form .seg { align-self: flex-start; }
.form { display: grid; grid-template-columns: 1fr 1fr; gap: 20px 28px; max-width: 820px; padding-top: 8px; }
.now { height: 42px; display: flex; align-items: center; padding: 0 16px; }
.now .mono { font-size: 20px; color: var(--accent); }
"""


def section(title, body_fn, desk=True, mb=("Finder", True, False), drop=True):
    tiles = []
    for cls, name in LOOKS:
        inner = body_fn(cls)
        if desk:
            tiles.append(f'<div class="desk">{menubar(*mb)}<div class="dropzone"{"" if drop else " style=\"justify-content:flex-end\""}>{inner}</div>'
                         f'<span class="look">{name}</span></div>')
        else:
            tiles.append(f'<div><h3 class="sec" style="margin-top:0">{name}</h3>{inner}</div>')
    return f'<h3 class="sec">{title}</h3><div class="looks"{" style=\"flex-direction:column\"" if not desk else ""}>{"".join(tiles)}</div>'


def main():
    html = f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>mackie-control GUI mockup</title>
<link rel="stylesheet" href="kit/base.css"><style>{CSS}</style></head><body>
{section("1 · Menu bar icon → the whole driver", panel)}
{section("2 · Fader or knob moved on the surface → top right, fades out", hud, mb=("Spotify", False, True))}
{section("3 · + next to the scene → save what the gear is doing now", save_dialog)}
{section("4 · Gear → profile: banks and what each fader drives", editor, desk=False)}
</body></html>"""
    Path(__file__).with_name("mockup.html").write_text(html)


if __name__ == "__main__":
    main()
