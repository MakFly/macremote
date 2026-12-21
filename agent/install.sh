#!/bin/sh
# Builds MacRemoteAgent.app, installs it in /Applications and (re)starts it as a
# login service (LaunchAgent). Safe to run again after every change.
# Run on the Mac, from the folder that holds main.swift and build.sh.
set -e
cd "$(dirname "$0")"
LABEL=com.macremote.agent
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
LOG="$HOME/macremote/agent.log"

sh build.sh
rm -rf /Applications/MacRemoteAgent.app
ditto MacRemoteAgent.app /Applications/MacRemoteAgent.app

mkdir -p "$HOME/Library/LaunchAgents" "$(dirname "$LOG")"
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key><array><string>/Applications/MacRemoteAgent.app/Contents/MacOS/macremote-agent</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>10</integer>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardErrorPath</key><string>$LOG</string>
  <key>StandardOutPath</key><string>$LOG</string>
</dict></plist>
EOF

if launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1; then
  launchctl kickstart -k "gui/$(id -u)/$LABEL"
else
  launchctl bootstrap "gui/$(id -u)" "$PLIST"
fi
sleep 4
tail -n 6 "$LOG"
