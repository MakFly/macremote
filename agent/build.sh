#!/bin/sh
# Builds MacRemoteAgent.app next to this script. Run it on the Mac.
# A real .app bundle is needed so macOS can list the agent under
# Confidentialité et sécurité > Accessibilité (a bare binary can't be added there).
set -e
cd "$(dirname "$0")"
APP=MacRemoteAgent.app
mkdir -p "$APP/Contents/MacOS"
cat > "$APP/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.macremote.agent</string>
  <key>CFBundleName</key><string>MacRemote Agent</string>
  <key>CFBundleDisplayName</key><string>MacRemote Agent</string>
  <key>CFBundleExecutable</key><string>macremote-agent</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>4</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>CFBundleIconFile</key><string>AppIcon</string>
</dict></plist>
EOF
swiftc -O -swift-version 5 main.swift -o "$APP/Contents/MacOS/macremote-agent"
# App icon (shown in System Settings next to "MacRemote Agent").
for ICONSET in AppIcon.iconset ../assets/icons/AppIcon.iconset; do
  if [ -d "$ICONSET" ]; then
    mkdir -p "$APP/Contents/Resources"
    iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
    break
  fi
done
# Stable identity (created once in signing/): TCC permissions then survive rebuilds.
# Falls back to ad-hoc signing, which makes macOS ask for the permissions again after each build.
KC="$PWD/signing/macremote-signing.keychain-db"
if [ -f "$KC" ] && [ -f signing/pass ]; then
  security unlock-keychain -p "$(cat signing/pass)" "$KC"
  ID=$(security find-identity -p codesigning "$KC" | awk '/MacRemote Signing/ {print $2; exit}')
  codesign --force --sign "$ID" --keychain "$KC" --identifier com.macremote.agent "$APP"
else
  echo "warning: no signing identity, using ad-hoc signature"
  codesign --force --sign - --identifier com.macremote.agent "$APP"
fi
echo "built $PWD/$APP"
