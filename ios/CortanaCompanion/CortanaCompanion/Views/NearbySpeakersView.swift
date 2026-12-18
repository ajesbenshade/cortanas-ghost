import CoreBluetooth
import SwiftUI
import UIKit

struct NearbySpeakersView: View {
    @EnvironmentObject private var central: SpeakerCentral
    @State private var showSetup = false

    var body: some View {
        List {
            if central.bluetoothState != .poweredOn {
                Section {
                    Text(bluetoothMessage)
                    if central.bluetoothState == .unauthorized,
                       let url = URL(string: UIApplication.openSettingsURLString) {
                        Link("Open Settings", destination: url)
                    }
                }
            } else if central.speakers.isEmpty {
                Text("Looking for nearby Cortana speakers…")
                    .foregroundColor(.secondary)
            }
            ForEach(central.speakers) { speaker in
                Button {
                    central.connect(speaker.id)
                    showSetup = true
                } label: {
                    HStack {
                        VStack(alignment: .leading) {
                            Text(speaker.name)
                            Text(connectionLabel(speaker.connection))
                                .font(.caption).foregroundColor(.secondary)
                        }
                        Spacer()
                        SignalBars(rssi: speaker.rssi)
                    }
                }
            }
        }
        .navigationTitle("Nearby Speakers")
        .navigationDestination(isPresented: $showSetup) {
            SpeakerSetupView()
        }
    }

    private var bluetoothMessage: String {
        switch central.bluetoothState {
        case .poweredOff: return "Bluetooth is off. Turn it on in Settings."
        case .unauthorized: return "Bluetooth access is required to find speakers."
        case .unsupported: return "This device does not support Bluetooth Low Energy."
        case .resetting: return "Bluetooth is restarting."
        default: return "Waiting for Bluetooth."
        }
    }

    private func connectionLabel(_ connection: NearbySpeaker.Connection) -> String {
        switch connection {
        case .available: return "Available"
        case .connecting: return "Connecting"
        case .connected: return "Connected"
        }
    }
}

struct SignalBars: View {
    let rssi: Int

    private var level: Int {
        if rssi >= -55 { return 4 }
        if rssi >= -67 { return 3 }
        if rssi >= -80 { return 2 }
        return 1
    }

    var body: some View {
        HStack(alignment: .bottom, spacing: 2) {
            ForEach(0..<4) { index in
                RoundedRectangle(cornerRadius: 1)
                    .fill(index < level ? Color.accentColor : Color.gray.opacity(0.3))
                    .frame(width: 4, height: CGFloat(4 + index * 3))
            }
        }
        .accessibilityLabel("Signal strength \(level) of 4")
    }
}
