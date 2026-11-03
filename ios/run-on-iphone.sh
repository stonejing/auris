#!/bin/bash
# Builds Auris and installs it on a connected iPhone. Run it on the Mac in Terminal (not over SSH:
# signing needs the Apple ID that Xcode keeps in the logged-in session), from this folder:
#   ./run-on-iphone.sh            the first iPhone that is connected and unlocked
#   ./run-on-iphone.sh <device>   a device's name or identifier (`xcrun devicectl list devices`)
set -euo pipefail
cd "$(dirname "$0")"
command -v xcodegen >/dev/null || PATH="/opt/homebrew/bin:$PATH"
xcodegen generate >/dev/null

device="${1:-}"
if [ -z "$device" ]; then
  device=$(xcrun devicectl list devices 2>/dev/null | awk '/available \(paired\)/ && /iPhone/ { print $3; exit }')
  [ -n "$device" ] || { echo "No iPhone is connected and unlocked (xcrun devicectl list devices)." >&2; exit 1; }
fi

xcodebuild -project Auris.xcodeproj -scheme Auris -configuration Release \
  -destination "generic/platform=iOS" -derivedDataPath build -allowProvisioningUpdates -quiet build
xcrun devicectl device install app --device "$device" build/Build/Products/Release-iphoneos/Auris.app
xcrun devicectl device process launch --device "$device" com.forgotway.auris || true
echo "Installed. With a free (Personal Team) account it runs for 7 days; run this again to renew."
