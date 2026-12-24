import SwiftUI

struct ProvisionProgress: View {
    @EnvironmentObject private var central: SpeakerCentral
    let ssid: String
    let retry: () -> Void
    let edit: () -> Void
    @State private var finishedWaiting = false

    private var result: ProvisionResult? {
        guard let value = central.result, value.ssid == nil || value.ssid == ssid else { return nil }
        return value
    }
    private var joined: Bool { result?.status == .connected || result?.status == .saved }
    private var vpn: Bool {
        result?.vpnConnected == true ||
        (central.status?.wifiSSID == ssid && central.status?.vpnConnected == true)
    }
    private var waiting: Bool { joined && central.status?.vpnEnabled == true && !vpn && !finishedWaiting }
    private var failed: Bool { !central.provisioning && !joined }

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            if failed {
                Label(result?.error?.message ?? central.error ?? "Connection interrupted",
                      systemImage: "exclamationmark.circle").font(.headline)
                Text("Check the network name, password and speaker range.").foregroundStyle(.secondary)
                if central.connection != .connected {
                    Button("Reconnect") { central.reconnect() }.disabled(central.connection == .connecting)
                } else if central.status?.provisioningAllowed == false { UnlockNotice() }
                Button("Try Again", action: retry).primaryAction()
                    .disabled(central.status?.provisioningAllowed != true || central.connection != .connected)
                Button("Edit Network", action: edit)
            } else {
                step("Sending credentials", done: joined || result?.status == .connecting, active: true)
                step("Joining \(ssid)", done: joined, active: result?.status == .connecting)
                if !joined || vpn || waiting {
                    step("Connecting home WireGuard VPN", done: joined && vpn, active: waiting)
                } else {
                    Label(central.status?.vpnEnabled == false ? "Home VPN off" : "Home VPN not connected",
                          systemImage: "minus.circle").foregroundStyle(.secondary)
                }
                step("Ready", done: joined && !waiting, active: false)
                if joined {
                    Text(result?.ip ?? (central.status?.wifiSSID == ssid ? central.status?.ip : nil) ?? "Wi-Fi connected")
                        .monospacedDigit().textSelection(.enabled)
                    if vpn { Text("WireGuard Up").badgeStyle() }
                }
            }
        }.panel()
            .task(id: waiting) {
                guard waiting else { return }
                for _ in 0..<6 {
                    do { try await Task.sleep(for: .seconds(2)) } catch { return }
                    central.refreshStatus()
                }
                finishedWaiting = true
            }
    }

    private func step(_ label: String, done: Bool, active: Bool) -> some View {
        HStack(spacing: 14) {
            if done { Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.ice) }
            else if active { ProgressView() }
            else { Image(systemName: "circle").foregroundStyle(.secondary) }
            Text(label).foregroundStyle(done || active ? .primary : .secondary)
        }
    }
}
