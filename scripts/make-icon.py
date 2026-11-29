"""Draw the app icon: the menu bar icon's three fader tracks, on the Neon palette (ui/theme.slint)."""
import sys
from PIL import Image, ImageDraw

S = 1024
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
# macOS icon grid: an 824 px rounded square centred in 1024.
m, r = 100, 185
d.rounded_rectangle((m, m, S - m, S - m), r, fill="#08080c", outline="#272731", width=6)
# Same layout as crates/mackie-gui/src/icon.rs (44 px grid), scaled into the square.
scale = (S - 2 * m) / 44
def box(x, y, w, h, **kw):
    d.rounded_rectangle((m + x * scale, m + y * scale, m + (x + w) * scale, m + (y + h) * scale), **kw)
for i, (track, cap) in enumerate([(10, 24), (21, 10), (32, 18)]):
    box(track, 6, 2, 32, radius=8, fill="#2c2f33")
    color = "#ff7a2f" if i == 1 else "#e2e5e9"
    box(track - 4, cap, 10, 6, radius=14, fill=color)
img.save(sys.argv[1])
