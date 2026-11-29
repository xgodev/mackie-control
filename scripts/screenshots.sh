#!/usr/bin/env bash
# Render the GUI with sample data (docs/screenshots/demo/*.slint) into docs/screenshots/*.png, headless.
#   SLINT_RENDER=/path/to/slint-render scripts/screenshots.sh
# slint-render takes <file.slint> <Component> <out.png> [width] [height]; the sizes are the windows' own.
set -euo pipefail
cd "$(dirname "$0")/.."
render=${SLINT_RENDER:-slint-render}
d=docs/screenshots
"$render" $d/demo/panel.slint PanelDemo $d/panel.png 544 540
"$render" $d/demo/hud.slint HudDemo $d/hud.png 380 136
"$render" $d/demo/editor.slint EditorDemo $d/editor.png 1040 640
