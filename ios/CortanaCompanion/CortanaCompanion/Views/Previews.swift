#if DEBUG
import SwiftUI
import CoreBluetooth

@MainActor
struct CompanionPreview: View {
    enum Scene: String { case scanning, found, locked, unlocked, joining, online, error }
    let scene: Scene
    @StateObject private var central: SpeakerCentral

    init(_ scene: Scene) {
        self.scene = scene
        let model = SpeakerCentral(live: false)
        model.bluetoothState = .poweredOn
        let id = UUID()
        if scene != .scanning {
            model.speakers = [
                NearbySpeaker(id: id, name: "Cortana Black", rssi: -46, connection: .connected),
                NearbySpeaker(id: UUID(), name: "Cortana White", rssi: -68, connection: .available)
            ]
        }
        model.connection = .connected
        model.selectedID = id
        model.status = SpeakerStatus(v: 1, deviceName: "Cortana Black", wifiConnected: true,
            wifiSSID: "Esbenshade", ip: "192.168.1.24", vpnEnabled: true, vpnAddress: "10.77.0.2/32",
            vpnConnected: scene != .unlocked, provisioningAllowed: scene != .locked,
            gateReason: scene == .locked ? .locked : .buttonWindow)
        model.networks = [
            WiFiNetwork(ssid: "Esbenshade", rssi: -42, security: .wpa3, saved: .primary),
            WiFiNetwork(ssid: "Aaron’s iPhone", rssi: -61, security: .wpa2, saved: .fallback),
            WiFiNetwork(ssid: "Guest", rssi: -76, security: .open, saved: nil)
        ]
        model.provisioning = scene == .joining
        model.result = ProvisionResult(v: 1, status: scene == .error ? .failed : .connecting,
            ssid: "Guest", ip: nil, mode: .fallback, vpnConnected: nil, error: scene == .error ? .wrongPassword : nil)
        _central = StateObject(wrappedValue: model)
    }

    var body: some View {
        NavigationStack {
            switch scene {
            case .scanning, .found: NearbySpeakersView()
            case .joining, .error: ProvisionProgress(ssid: "Guest", retry: {}, edit: {}).padding()
            default: SpeakerSetupView()
            }
        }.environmentObject(central).tint(.ice)
    }
}

#Preview("Scanning") { CompanionPreview(.scanning) }
#Preview("Found") { CompanionPreview(.found) }
#Preview("Locked") { CompanionPreview(.locked) }
#Preview("Unlocked") { CompanionPreview(.unlocked) }
#Preview("Joining") { CompanionPreview(.joining) }
#Preview("VPN connected") { CompanionPreview(.online) }
#Preview("Wrong password") { CompanionPreview(.error) }
#endif
