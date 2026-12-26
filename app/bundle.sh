#!/bin/bash
# Builds Coble.app from the engine that `make` has built and the app in here.
# usage: app/bundle.sh [folder]     (default: app/src-tauri/target)
# CODESIGN_IDENTITY picks a certificate. Without one the app only runs on the Mac that built it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here/src-tauri/target}
mkdir -p "$out"
app=$(cd "$out" && pwd)/Coble.app
cd "$here"
root=..
sign=(codesign --force --sign "${CODESIGN_IDENTITY:--}")
# Apple only notarizes apps with these two.
[ -z "${CODESIGN_IDENTITY:-}" ] || sign+=(--options runtime --timestamp)

for file in target/release/coble out/Image out/rootfs.erofs coble.entitlements; do
  [ -f "$root/$file" ] || { echo "$file is missing: build the engine with make first" >&2; exit 1; }
done
(cd src-tauri && cargo build --release)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/guest"
# Not "Coble": file names ignore case here, and the engine's command is "coble".
cp src-tauri/target/release/coble-app "$root/target/release/coble" "$app/Contents/MacOS/"
cp -c "$root/out/Image" "$root/out/rootfs.erofs" "$app/Contents/Resources/guest/"
cp src-tauri/icons/icon.icns ui/vendor/LICENSE-*.txt "$app/Contents/Resources/"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/Cargo.toml)
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.coble.app</string>
  <key>CFBundleName</key><string>Coble</string>
  <key>CFBundleExecutable</key><string>coble-app</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

"${sign[@]}" --entitlements "$root/coble.entitlements" "$app/Contents/MacOS/coble"
"${sign[@]}" "$app"
codesign --verify --strict "$app"
du -sh "$app" | cut -f1 | xargs echo "$app"
