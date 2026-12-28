#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --locked --target-dir target
contents="target/SnowNote Phase 0.app/Contents"
mkdir -p "$contents/MacOS"
cp target/debug/snownote-phase0 "$contents/MacOS/"
cat > "$contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>snownote-phase0</string>
  <key>CFBundleName</key><string>SnowNote Phase 0</string>
  <key>CFBundleIdentifier</key><string>dev.snownote.phase0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$contents/Info.plist"
