# Auris for iOS

SwiftUI, iOS 17+. Listens to the books on the Auris Cloud shelf; reading position and speaking rate
sync with the desktop app and the web page (docs/sync-design.md §9).

- `Reader.swift`: keeps eight sentences queued in an `AVQueuePlayer`, so reading carries on with the
  screen locked; each clip is downloaded once into Caches. Lock screen and headphone controls, the
  position saved at most every 10 s (and on pause, a jump or going to the background), and picked
  up from other devices on coming back to the foreground.
- `CloudClient.swift` / `Account.swift`: the cloud's API and the device token (Keychain).
- `LibraryView.swift`, `PlayerView.swift`, `LoginView.swift`: the screens.

## Building

The Xcode project is generated from `project.yml` with [XcodeGen](https://github.com/yonaskolb/XcodeGen)
(`brew install xcodegen`) and is not in git. On the Mac:

```bash
cd ios
xcodegen generate
open Auris.xcodeproj
```

Once, in Xcode → Settings → Accounts, sign in with the Apple ID of team `V2MY77995T` (a free
Personal Team: an install lasts 7 days). Then, with the iPhone connected and unlocked, either Run in
Xcode or, in Terminal on the Mac:

```bash
./run-on-iphone.sh
```

Signing does not work over SSH (Xcode's account lives in the logged-in session).

## Trying it in the simulator

Debug builds read `AURIS_TEST_USER` + `AURIS_TEST_PASSWORD` (log in; `AURIS_TEST_URL` for another server), `AURIS_TEST_OPEN` (open the first
book) and `AURIS_TEST_PLAY` (and read it) from the environment (`DebugLaunch.swift`), so a script can
drive it: `SIMCTL_CHILD_AURIS_TEST_PLAY=1 xcrun simctl launch <sim> com.forgotway.auris`. With the
cloud running on another machine, `ssh -R 18090:127.0.0.1:18090 mac-mini` makes it
`http://127.0.0.1:18090` in the simulator.
