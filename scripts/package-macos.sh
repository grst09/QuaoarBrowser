#!/usr/bin/env bash
# Builds target/package/Quaoar.app and Quaoar-<version>-macos-<arch>.dmg.
# Run on a Mac with Xcode command line tools (xcode-select --install).
#
# Signing (optional):
#   MACOS_SIGN_IDENTITY="Developer ID Application: Name (TEAMID)"  sign for distribution
#   NOTARY_PROFILE=<keychain profile>  also notarize and staple (see `xcrun notarytool store-credentials`)
# Without an identity the app is signed ad hoc: it runs on this Mac; on
# others, right-click > Open the first time (or `xattr -dr com.apple.quarantine Quaoar.app`).
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
export CEF_PATH="${CEF_PATH:-$HOME/.local/share/cef}"

VERSION=$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="quaoar"))')
ARCH=$(uname -m)   # arm64 or x86_64
BUNDLE_ID=io.github.grst09.quaoar
OUT=$ROOT/target/package
APP=$OUT/Quaoar.app
mkdir -p "$OUT"

echo "==> Building Quaoar $VERSION (release, $ARCH)"
cargo build --release -p quaoar --bin quaoar --bin quaoar_helper
FRAMEWORK=$(find "$CEF_PATH" -maxdepth 4 -type d -name "Chromium Embedded Framework.framework" | head -n1)
[ -n "$FRAMEWORK" ] || { echo "CEF framework not found under $CEF_PATH" >&2; exit 1; }

plist() { # plist <path> <executable> <bundle id> <is helper: 0|1>
  local extra=""
  if [ "$4" = 1 ]; then
    extra="<key>LSUIElement</key><string>1</string>"
  else
    extra="<key>CFBundleIconFile</key><string>Quaoar.icns</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSCameraUsageDescription</key><string>Websites can ask to use your camera.</string>
  <key>NSMicrophoneUsageDescription</key><string>Websites can ask to use your microphone.</string>
  <key>NSBluetoothAlwaysUsageDescription</key><string>Websites can ask to use Bluetooth devices.</string>
  <key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>Web site URL</string>
    <key>CFBundleURLSchemes</key><array><string>http</string><string>https</string></array>
  </dict></array>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>HTML document</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSItemContentTypes</key><array><string>public.html</string></array>
  </dict></array>"
  fi
  cat > "$1" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$2</string>
  <key>CFBundleDisplayName</key><string>$2</string>
  <key>CFBundleExecutable</key><string>$2</string>
  <key>CFBundleIdentifier</key><string>$3</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSEnvironment</key><dict><key>MallocNanoZone</key><string>0</string></dict>
  $extra
</dict>
</plist>
PLIST
}

echo "==> Assembling Quaoar.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"
cp target/release/quaoar "$APP/Contents/MacOS/Quaoar"
cp assets/Quaoar.icns "$APP/Contents/Resources/"
plist "$APP/Contents/Info.plist" Quaoar "$BUNDLE_ID" 0
# ditto keeps the framework's symlinks and extended attributes intact.
ditto "$FRAMEWORK" "$APP/Contents/Frameworks/Chromium Embedded Framework.framework"
# Chromium looks for helpers named after the main executable.
for kind in "" " (GPU)" " (Renderer)" " (Plugin)" " (Alerts)"; do
  name="Quaoar Helper$kind"
  h="$APP/Contents/Frameworks/$name.app"
  mkdir -p "$h/Contents/MacOS"
  cp target/release/quaoar_helper "$h/Contents/MacOS/$name"
  id_suffix=$(echo "$kind" | tr -d ' ()' | tr '[:upper:]' '[:lower:]')
  plist "$h/Contents/Info.plist" "$name" "$BUNDLE_ID.helper${id_suffix:+.$id_suffix}" 1
done

echo "==> Signing"
IDENTITY="${MACOS_SIGN_IDENTITY:--}"
SIGN=(codesign --force --sign "$IDENTITY")
[ "$IDENTITY" != "-" ] && SIGN+=(--timestamp --options runtime --entitlements assets/macos/entitlements.plist)
# Inside out: framework, helpers, then the app.
"${SIGN[@]}" "$APP/Contents/Frameworks/Chromium Embedded Framework.framework"
for h in "$APP"/Contents/Frameworks/*.app; do "${SIGN[@]}" "$h"; done
"${SIGN[@]}" "$APP"
codesign --verify --deep --strict "$APP"

DMG=$OUT/Quaoar-$VERSION-macos-$ARCH.dmg
echo "==> $(basename "$DMG")"
STAGE=$(mktemp -d)
ditto "$APP" "$STAGE/Quaoar.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -quiet -volname "Quaoar" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
rm -rf "$STAGE"
[ "$IDENTITY" != "-" ] && codesign --force --sign "$IDENTITY" --timestamp "$DMG"

if [ -n "${NOTARY_PROFILE:-}" ]; then
  echo "==> Notarizing"
  xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
fi

echo
echo "Built:"
du -sh "$APP" "$DMG" | sed 's/^/  /'
