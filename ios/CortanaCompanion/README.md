# Cortana Companion

The iPhone companion supports native Wi-Fi setup with the Cortana v1 Bluetooth service. The full speaker dashboard opens inside the app using Safari. Dashboard access works independently of Bluetooth when you know the speaker’s address.

## Build and run

On macOS, install Xcode 15 or later (with the iOS SDK, Swift 5.9 or later) and XcodeGen, then:

```sh
brew install xcodegen
cd ios/CortanaCompanion
xcodegen generate
open CortanaCompanion.xcodeproj
```

In Xcode, select your development team and, if necessary, a unique bundle identifier under Signing & Capabilities. Select an iPhone running iOS 16 or later and run the app. Grant Bluetooth permission. The iOS Simulator cannot scan as a CoreBluetooth central; use a real iPhone and a BLE-enabled speaker for end-to-end testing. Run the `CortanaCompanion` scheme's tests in Xcode.

## Using the companion

Choose a nearby speaker to scan for Wi-Fi. If setup is locked, hold Mic Mute for three seconds. The app checks for unlock every two seconds. Choose Travel / Fallback to keep your primary network, or Primary to make the new network your first choice.

Save a travel preset from discovery, or opt in when joining a network. For Personal Hotspot, enter the iPhone’s name and hotspot password manually. Presets are stored in this device’s Keychain and are available while unlocked. Tap a preset on an unlocked speaker to join immediately. Remove a preset using its trash button.

Open Dashboard loads the speaker’s own HTTPS interface. Sound, Lights, and Settings go directly to those pages. For remote access, use Open dashboard by address with the speaker’s reachable VPN address. The speaker must serve the updated web build to display the new theme. Safari handles certificate checks.

## Simulator previews

Use the SwiftUI previews or set the Debug simulator scheme’s COMPANION_PREVIEW environment variable to scanning, found, locked, unlocked, joining, online, or error. These fixtures do not connect to Bluetooth. Remove the variable for normal startup.

## Bluetooth reads

CoreBluetooth manages the CCCD and any ATT Read Blob continuation internally. It delivers reads and notifications through the same callback, so the app temporarily disables notifications on each characteristic while reading its initial value, then resubscribes. A change during that brief interval may not be observed until the next update. The app requests each subsequent framed value with another characteristic read; writes use the negotiated maximum with response. A 7-bit sequence limits a single message to 128 frames even when the 4096-byte message limit has not been reached.
