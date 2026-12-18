import SwiftUI

struct SpeakerSetupView: View {
    @EnvironmentObject private var central: SpeakerCentral
    @State private var ssid = ""
    @State private var password = ""
    @State private var showPassword = false
    @State private var showHotspotHint = false
    @State private var mode: ProvisionMode = .fallback

    var body: some View {
        Form {
            Section("Speaker") {
                if central.connection == .connecting {
                    ProgressView("Connecting…")
                } else if central.connection == .available {
                    Text("Disconnected")
                    Button("Reconnect") { central.reconnect() }
                }
                if let status = central.status {
                    LabeledContent("Name", value: status.deviceName)
                    LabeledContent("Wi-Fi", value: status.wifiConnected ? "Connected" : "Disconnected")
                    if let ssid = status.wifiSSID { LabeledContent("Network", value: ssid) }
                    if let ip = status.ip { LabeledContent("IP address", value: ip) }
                    LabeledContent("WireGuard", value: status.vpnEnabled ? "Enabled" : "Disabled")
                    if let address = status.vpnAddress { LabeledContent("VPN address", value: address) }
                    LabeledContent("VPN", value: status.vpnConnected ? "Connected" : "Disconnected")
                    LabeledContent("Provisioning", value: status.provisioningAllowed ? "Allowed" : "Locked")
                    Text("Gate: \(gateLabel(status.gateReason))").font(.caption).foregroundColor(.secondary)
                    if !status.provisioningAllowed {
                        Text("Hold the Mic button until the speaker enters Wi-Fi setup, or turn on the BLE provisioning window in the speaker dashboard. Provisioning is also open when the speaker has no Wi-Fi.")
                            .font(.caption)
                    }
                    if status.vpnConnected && central.result?.status == .connected {
                        Text("Connected to home over WireGuard").foregroundColor(.green)
                    }
                }
            }
            if let error = central.error {
                Section { Text(error).foregroundColor(.red) }
            }
            Section("Nearby Wi-Fi") {
                Button("Scan Nearby Wi-Fi") { central.scanWiFi() }
                    .disabled(central.connection != .connected || central.scanningWiFi)
                if central.scanningWiFi { ProgressView("Scanning…") }
                ForEach(central.networks) { network in
                    Button {
                        ssid = network.ssid
                    } label: {
                        HStack {
                            Text(network.ssid)
                            if network.security != .open { Image(systemName: "lock.fill") }
                            if let saved = network.saved {
                                Text("Saved (\(saved.rawValue))").font(.caption).foregroundColor(.secondary)
                            }
                            Spacer()
                            SignalBars(rssi: network.rssi)
                        }
                    }
                }
            }
            Section("Wi-Fi network") {
                TextField("SSID", text: $ssid)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                HStack {
                    Group {
                        if showPassword { TextField("Password", text: $password) }
                        else { SecureField("Password", text: $password) }
                    }
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    Button(showPassword ? "Hide" : "Show") { showPassword.toggle() }
                        .buttonStyle(.borderless)
                }
                Button("Use this iPhone's Personal Hotspot") { showHotspotHint.toggle() }
                if showHotspotHint {
                    Text("Enter the hotspot name (Settings > General > About > Name) and its Wi-Fi password (Settings > Personal Hotspot). iOS does not let apps read the hotspot password.")
                        .font(.caption).foregroundColor(.secondary)
                }
                Picker("Mode", selection: $mode) {
                    Text("Fallback").tag(ProvisionMode.fallback)
                    Text("Primary").tag(ProvisionMode.primary)
                }
                .pickerStyle(.segmented)
                Text(mode == .fallback ? "Join when home Wi-Fi isn't available" : "Make this the main network (current home Wi-Fi is kept as a fallback)")
                    .font(.caption).foregroundColor(.secondary)
                Button("Send") {
                    central.provision(ssid: ssid, password: password, mode: mode)
                    password = ""
                }
                .disabled(ssid.isEmpty || central.connection != .connected ||
                          central.status?.provisioningAllowed != true || central.provisioning)
            }
            if let result = central.result {
                Section("Result") {
                    switch result.status {
                    case .idle: Text("Ready")
                    case .connecting: ProgressView("Connecting to \(result.ssid ?? "Wi-Fi")…")
                    case .connected:
                        Text("Connected\(result.ip.map { " (\($0))" } ?? "")")
                    case .failed: Text(result.error?.message ?? "Provisioning failed").foregroundColor(.red)
                    }
                }
            } else if central.provisioning {
                Section("Result") { ProgressView("Sending…") }
            }
        }
        .navigationTitle("Speaker Setup")
        .onDisappear { password = "" }
    }

    private func gateLabel(_ reason: GateReason) -> String {
        switch reason {
        case .wifiDisconnected: return "Wi-Fi disconnected"
        case .setupAP: return "Setup access point"
        case .buttonWindow: return "Mic button window"
        case .dashboardWindow: return "Dashboard window"
        case .locked: return "Locked"
        }
    }
}
