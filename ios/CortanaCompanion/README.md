# Cortana Companion

The iPhone companion supports native Wi-Fi setup with the Cortana v1 Bluetooth service. Native Speaker Controls talk to each speaker over HTTPS using that speaker’s Invoke Local CA. Cortana White and Cortana Black stay independent; grouping is behind an Advanced confirmation.

## Build and run

On macOS, install Xcode 15 or later (with the iOS SDK, Swift 5.9 or later) and XcodeGen, then:

```sh
brew install xcodegen
cd ios/CortanaCompanion
xcodegen generate
open CortanaCompanion.xcodeproj
```

In Xcode, select your development team and, if necessary, a unique bundle identifier under Signing & Capabilities. Enable the App Group `group.com.cortanasghost.companion` for both the app and the widget. Select an iPhone running iOS 16 or later and run the app. Grant Bluetooth and Local Network permission. The iOS Simulator cannot scan as a CoreBluetooth central; use a real iPhone and a BLE-enabled speaker for end-to-end testing. Run the `CortanaCompanion` scheme's tests in Xcode.

## Using the companion

**My Speakers** lists saved White/Black (and any other) addresses. Tap one to open native controls. **Nearby (Bluetooth)** stays below for first-time setup and travel Wi-Fi.

Choose a nearby speaker to scan for Wi-Fi. If setup is locked, hold Mic Mute for three seconds. The app checks for unlock every two seconds. Choose Travel / Fallback to keep your primary network, or Primary to make the new network your first choice.

Save a travel preset from discovery, or opt in when joining a network. For Personal Hotspot, enter the iPhone’s name and hotspot password manually. Presets are stored in this device’s Keychain and are available while unlocked. Tap a preset on an unlocked speaker to join immediately. Remove a preset using its trash button.

Speaker Controls is the primary action. The web dashboard opens in an in-app view that trusts the speaker certificate. Safari is no longer required for daily control.

For remote access, add the speaker’s reachable WireGuard address. The speaker must serve the updated web build to display the new theme.

Timers, alarms and reminders talk to the voice bridge. On the LAN that is typically `192.168.1.120:8765` with `BRIDGE_TOKEN`. The host and token are stored in Keychain after a successful connect.

## Simulator previews

Use the SwiftUI previews or set the Debug simulator scheme’s COMPANION_PREVIEW environment variable to scanning, found, locked, unlocked, joining, online, or error. These fixtures do not connect to Bluetooth. Remove the variable for normal startup.

## Bluetooth reads

CoreBluetooth manages the CCCD and any ATT Read Blob continuation internally. It delivers reads and notifications through the same callback, so the app temporarily disables notifications on each characteristic while reading its initial value, then resubscribes. A change during that brief interval may not be observed until the next update. The app requests each subsequent framed value with another characteristic read; writes use the negotiated maximum with response. A 7-bit sequence limits a single message to 128 frames even when the 4096-byte message limit has not been reached.

## Device validation

1. Launch on a physical iPhone on home Wi-Fi. Confirm My Speakers can open `192.168.1.84` and `192.168.1.19` independently.
2. Allow Local Network. Confirm HTTPS controls connect without installing the CA in Settings.
3. If a speaker was reflashed, confirm the certificate-changed screen and Trust New Certificate.
4. Scan Bluetooth, unlock with Mic Mute, join a travel network, and confirm the flow times out instead of hanging if the speaker walks away.
5. Confirm grouping stays off unless Advanced → Join group is confirmed.
6. Add the Lock Screen widget and confirm it shows the last paired speaker name.
7. Open Timers, leave, and reopen: the bridge host and token should restore from Keychain.
