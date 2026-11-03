#!/bin/bash
# Builds Auris and installs it on a connected iPhone. Run it on the Mac in Terminal (not over SSH:
# signing needs the Apple ID that Xcode keeps in the logged-in session), from this folder:
#   ./run-on-iphone.sh            the first iPhone that is connected
#   ./run-on-iphone.sh <device>   a device's name or identifier (`xcrun devicectl list devices`)
set -euo pipefail
cd "$(dirname "$0")"
command -v xcodegen >/dev/null || PATH="/opt/homebrew/bin:$PATH"
xcodegen generate >/dev/null

device="${1:-}"
if [ -z "$device" ]; then
  device=$(xcrun devicectl list devices 2>/dev/null | awk '/ connected/ && /iPhone/ { print $3; exit }')
  [ -n "$device" ] || { echo "No iPhone is connected (xcrun devicectl list devices)." >&2; exit 1; }
fi
# Building for this very device lets Xcode register it with the team and make a profile for it.
udid=$(xcrun devicectl device info details --device "$device" 2>/dev/null | awk '/ udid: / { print $NF; exit }')
[ -n "$udid" ] || { echo "Cannot read the UDID of $device; is it unlocked?" >&2; exit 1; }

xcodebuild -project Auris.xcodeproj -scheme Auris -configuration Release \
  -destination "id=$udid" -derivedDataPath build -allowProvisioningUpdates -allowProvisioningDeviceRegistration -quiet build
xcrun devicectl device install app --device "$device" build/Build/Products/Release-iphoneos/Auris.app
xcrun devicectl device process launch --device "$device" com.forgotway.auris || true
echo "Installed. With a free (Personal Team) account it runs for 7 days; run this again to renew."
