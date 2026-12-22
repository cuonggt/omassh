#!/bin/bash
# Bundle a local development build without a signing identity or an install step.
set -eu
cd "$(dirname "$0")/.."
command -v rsvg-convert >/dev/null || { echo "Install librsvg for rsvg-convert to build the icon." >&2; exit 1; }
target=${CARGO_TARGET_DIR:-target}
cargo build --locked -p omassh-app --target-dir "$target"
app="$target/debug/Omassh.app"
icons="$target/debug/Omassh.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [ "$scale" -eq 2 ]; then suffix="@2x"; fi
        rsvg-convert -w "$((size*scale))" crates/omassh-app/assets/omassh.svg \
            -o "$icons/icon_${size}x${size}${suffix}.png"
    done
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Omassh.icns"
install -m 755 "$target/debug/omassh-app" "$app/Contents/MacOS/Omassh"
mkdir -p "$app/Contents/Helpers"
go build -mod=readonly -trimpath -ldflags="-s -w" -o "$app/Contents/Helpers/omassh-import" ./hack/desktop-import
codesign --force --sign - --timestamp=none "$app/Contents/Helpers/omassh-import"
licenses="$app/Contents/Resources/Licenses"
mkdir -p "$licenses"
cp LICENSE crates/omassh-terminal/{NOTICE,LICENSE-APACHE,LICENSE-GHOSTTY} "$licenses/"
cp crates/ghostty-sys/NOTICE "$licenses/NOTICE-ghostty-sys"
cp "$(go env GOROOT)/LICENSE" "$licenses/LICENSE-Go"
cp "$(go list -mod=readonly -m -f '{{.Dir}}' go.etcd.io/bbolt)/LICENSE" "$licenses/LICENSE-bbolt"
cp "$(go list -mod=readonly -m -f '{{.Dir}}' golang.org/x/sys)/LICENSE" "$licenses/LICENSE-x-sys"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Omassh</string>
  <key>CFBundleIdentifier</key><string>dev.omassh.desktop</string>
  <key>CFBundleName</key><string>Omassh</string>
  <key>CFBundleDisplayName</key><string>Omassh</string>
  <key>CFBundleIconFile</key><string>Omassh.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>NSAppleEventsUsageDescription</key><string>Open a reviewed SSH connection in Terminal when you choose External.</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict "$app"
echo "$app"
