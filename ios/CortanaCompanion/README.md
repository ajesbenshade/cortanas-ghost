# Cortana Companion

Native iPhone Wi-Fi provisioning for speakers implementing the Cortana provisioning v1 BLE service. The firmware service is being developed separately; this app requires a speaker running that service.

## Build and run

On macOS, install Xcode 15 or later (with the iOS SDK, Swift 5.9 or later) and XcodeGen, then:

```sh
brew install xcodegen
cd ios/CortanaCompanion
xcodegen generate
open CortanaCompanion.xcodeproj
```

In Xcode, select your development team and, if necessary, a unique bundle identifier under Signing & Capabilities. Select an iPhone running iOS 16 or later and run the app. Grant Bluetooth permission. The iOS Simulator cannot scan as a CoreBluetooth central; use a real iPhone and a BLE-enabled speaker for end-to-end testing. Run the `CortanaCompanion` scheme's tests in Xcode.

Choose a speaker, open its provisioning window if necessary, scan or enter a network, and send its credentials. Fallback is the default. For Personal Hotspot, enter the iPhone's name and hotspot password manually; iOS does not expose that password to apps. The app does not save or log passwords.

CoreBluetooth manages the CCCD and any ATT Read Blob continuation internally. It delivers reads and notifications through the same callback, so the app temporarily disables notifications on each characteristic while reading its initial value, then resubscribes. A change during that brief interval may not be observed until the next update. The app requests each subsequent framed value with another characteristic read; writes use the negotiated maximum with response. A 7-bit sequence limits a single message to 128 frames even when the 4096-byte message limit has not been reached.
