#!/bin/sh
# Developer build for local testing. Release signing and notarization are separate.
set -eu
cd "$(dirname "$0")/../.."
cargo build --locked --bin SnowNote --target-dir target
app="target/SnowNote.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
cp packaging/macos/Info.plist "$contents/"
cp target/debug/SnowNote "$contents/MacOS/SnowNote.new"
mv "$contents/MacOS/SnowNote.new" "$contents/MacOS/SnowNote"
sips -s format icns assets/snownote.ico --out "$contents/Resources/SnowNote.icns" >/dev/null
cp assets/kubai/LICENSE "$contents/Resources/Kubai-LICENSE.txt"
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$PWD/$app"
