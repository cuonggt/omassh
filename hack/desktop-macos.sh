#!/bin/bash
# Builds Omassh.app.
#
#   hack/desktop-macos.sh            a quick one from a debug build, for here
#   hack/desktop-macos.sh --release  the download: a disk image for Apple
#                                    silicon and Intel
#
# Both are signed for this Mac alone unless OMASSH_SIGN names a Developer ID
# certificate. OMASSH_NOTARY names a keychain profile made with `xcrun
# notarytool store-credentials`, and sends the image to Apple to be notarized.
# Without that, macOS warns everyone who downloads it.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v rsvg-convert >/dev/null || { echo "Install librsvg for rsvg-convert to build the icon." >&2; exit 1; }
target=${CARGO_TARGET_DIR:-target}
sign=${OMASSH_SIGN:--}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/omassh-app/Cargo.toml | head -1)
# The oldest macOS that Ghostty's terminal is built for.
oldest=13.0

if [ "${1:-}" = --release ]; then
    # Not for the quick one. Cargo would build everything again after it.
    export MACOSX_DEPLOYMENT_TARGET=$oldest
    # Panic messages name the source files they come from. Without this the
    # download would carry the home folder of whoever built it.
    export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
    out="$target/download"
    # An older image left here would get uploaded along with this one.
    rm -rf "$out"
    binaries=()
    triples="aarch64-apple-darwin x86_64-apple-darwin"
    for triple in $triples; do
        cargo build --release --locked -p omassh-app --target "$triple" --target-dir "$target"
        binaries+=("$target/$triple/release/omassh-app")
    done
else
    out="$target/debug"
    triples=$(rustc -vV | sed -n 's/^host: //p')
    cargo build --locked -p omassh-app --target-dir "$target"
    binaries=("$target/debug/omassh-app")
fi

app="$out/Omassh.app"
icons="$out/Omassh.iconset"
# Start clean. Anything an older build left in the bundle would be signed again.
rm -rf "$app" "$icons"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
for size in 16 32 128 256 512; do
    rsvg-convert -w "$size" crates/omassh-app/assets/omassh.svg -o "$icons/icon_${size}x${size}.png"
    rsvg-convert -w "$((size * 2))" crates/omassh-app/assets/omassh.svg -o "$icons/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Omassh.icns"
lipo -create "${binaries[@]}" -output "$app/Contents/MacOS/Omassh"
chmod 755 "$app/Contents/MacOS/Omassh"
licenses="$app/Contents/Resources/Licenses"
mkdir -p "$licenses"
cp LICENSE crates/omassh-terminal/{NOTICE,LICENSE-APACHE,LICENSE-GHOSTTY} "$licenses/"
cp crates/ghostty-sys/NOTICE "$licenses/NOTICE-ghostty-sys"
# shellcheck disable=SC2086 # One argument for each target.
python3 hack/licenses.py $triples > "$licenses/THIRD-PARTY.txt"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Omassh</string>
  <key>CFBundleIdentifier</key><string>dev.omassh.desktop</string>
  <key>CFBundleName</key><string>Omassh</string>
  <key>CFBundleDisplayName</key><string>Omassh</string>
  <key>CFBundleIconFile</key><string>Omassh.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$oldest</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSAppleEventsUsageDescription</key><string>Open a reviewed SSH connection in Terminal when you choose External.</string>
  <key>NSLocalNetworkUsageDescription</key><string>Connect to the SSH hosts on your own network.</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

# Apple only notarizes an app that gives up a few liberties. The one it asks
# back is to open Terminal for an external login.
rights="$out/entitlements.plist"
cat > "$rights" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>com.apple.security.automation.apple-events</key><true/>
</dict></plist>
PLIST
stamp=--timestamp
if [ "$sign" = - ]; then stamp=--timestamp=none; fi
codesign --force --options runtime --entitlements "$rights" --sign "$sign" "$stamp" "$app"
codesign --verify --strict "$app"
if [ "${1:-}" != --release ]; then
    echo "$app"
    exit
fi

image="$out/Omassh-$version-macos.dmg"
staged="$out/image"
rm -rf "$staged" "$image"
mkdir "$staged"
cp -R "$app" "$staged/"
ln -s /Applications "$staged/Applications"
hdiutil create -quiet -volname "Omassh $version" -srcfolder "$staged" -format ULFO "$image"
rm -rf "$staged"
if [ "$sign" != - ]; then codesign --sign "$sign" --timestamp "$image"; fi
if [ -n "${OMASSH_NOTARY:-}" ]; then
    xcrun notarytool submit "$image" --keychain-profile "$OMASSH_NOTARY" --wait
    xcrun stapler staple "$image"
fi
echo "$image"
