#!/usr/bin/env bash
# Build Mackie.app and Mackie-<version>.dmg in dist/.
#   scripts/make-dmg.sh
# Opening the app installs the bridge as a LaunchAgent that runs the binary inside the app
# (crates/mackie-control/src/service.rs, open_app), so it starts at login with the menu bar icon.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/update-libs.sh
cargo build --release --locked -p mackie-control
target=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
version=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="mackie-control"))')

dist=dist
app="$dist/Mackie.app"
rm -rf "$app" "$dist/Mackie-$version.dmg"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/mackie" "$app/Contents/MacOS/mackie"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 scripts/make-icon.py "$work/icon.png"
iconset="$work/AppIcon.iconset"
mkdir "$iconset"
for s in 16 32 128 256 512; do
  sips -z $s $s "$work/icon.png" --out "$iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$work/icon.png" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Mackie</string>
  <key>CFBundleDisplayName</key><string>Mackie</string>
  <key>CFBundleIdentifier</key><string>com.github.xgodev.mackie-control</string>
  <key>CFBundleExecutable</key><string>mackie</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key><string>Mackie controls players such as Spotify and Music from the surface.</string>
</dict>
</plist>
PLIST

codesign --force --sign - --timestamp=none "$app/Contents/MacOS/mackie"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"

stage="$work/dmg"
mkdir "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname "Mackie $version" -srcfolder "$stage" -ov -format UDZO "$dist/Mackie-$version.dmg"
echo "$dist/Mackie-$version.dmg"
