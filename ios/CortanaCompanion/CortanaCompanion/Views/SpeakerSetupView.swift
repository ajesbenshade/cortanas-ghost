import SwiftUI

struct SpeakerSetupView: View {
    @EnvironmentObject private var central: SpeakerCentral
    @StateObject private var store = KeychainStore()
    @State private var choice: NetworkChoice?
    @State private var dashboard: Dashboard?
    @State private var help = false
    @State private var removing: TravelPreset?
    @Environment(\.scenePhase) private var scene

    private var status: SpeakerStatus? { central.status }
    private var connected: Bool { central.connection == .connected }
    private var locked: Bool { connected && status?.provisioningAllowed == false }
    private var name: String {
        status?.deviceName ?? central.speakers.first { $0.id == central.selectedID }?.name ?? "Speaker"
    }
    private var tint: Color {
        guard connected else { return central.connection == .connecting ? .secondary : .red }
        return status?.vpnConnected == true && status?.wifiConnected == true ? .ice : .orange
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                hero
                if locked { UnlockNotice().transition(.opacity.combined(with: .move(edge: .top))) }
                if let error = central.error { Text(error).foregroundStyle(.red).panel() }
                if connected {
                    if status?.provisioningAllowed == true {
                        Label("Wi-Fi setup unlocked", systemImage: "lock.open").badgeStyle()
                    }
                    networks
                }
                travel
                if let status { Details(status: status) }
            }.padding().frame(maxWidth: 620)
                .animation(.spring(response: 0.4, dampingFraction: 0.88), value: locked)
        }.background(Color.ink.ignoresSafeArea()).navigationBarTitleDisplayMode(.inline)
            .navigationTitle("Speaker")
            .refreshable { central.refreshStatus(); central.scanWiFi() }
            .task(id: locked && scene == .active) {
                guard locked, scene == .active else { return }
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .seconds(2)) } catch { return }
                    if locked { central.refreshStatus() }
                }
            }
            .onChange(of: scene) { if $0 == .active { central.refreshStatus() } }
            .onChange(of: central.status?.ip) { _ in rememberSpeaker() }
            .onAppear { rememberSpeaker() }
            .sheet(item: $choice) { ConnectSheet(choice: $0, store: store) }
            .sheet(isPresented: $help) { HotspotHelp() }
            .fullScreenCover(item: $dashboard) { $0.ignoresSafeArea() }
            .confirmationDialog("Remove \(removing?.ssid ?? "") from Keychain?",
                isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                titleVisibility: .visible, presenting: removing) { preset in
                    Button("Remove", role: .destructive) { store.store(preset, remove: true) }
                }
    }

    private var hero: some View {
        VStack(spacing: 14) {
            ZStack {
                Landscape().padding(.horizontal, -18)
                Circle().fill(tint.opacity(0.12)).frame(width: 142).blur(radius: 12)
                Circle().stroke(tint.opacity(0.4)).frame(width: 142)
                Invoke(name: name, light: tint, height: 114)
            }.frame(height: 164)
            Text(name).font(.system(.title, design: .serif)).multilineTextAlignment(.center)
            if connected, let status {
                ViewThatFits {
                    HStack { pills(status) }
                    VStack { pills(status) }
                }
                if let url = status.dashboardURL {
                    NavigationLink { SpeakerControls(url: url) } label: {
                        Label("Speaker Controls", systemImage: "waveform").frame(maxWidth: .infinity)
                    }.primaryAction()
                    Button { dashboard = Dashboard(url: url) } label: {
                        Label("Open Web Dashboard", systemImage: "slider.horizontal.3").frame(minHeight: 44)
                    }
                    Text("Opens in the app and trusts this speaker’s local certificate.")
                        .font(.footnote).foregroundStyle(.secondary)
                    HStack {
                        ForEach(["Sound", "Lights", "Settings"], id: \.self) { page in
                            Button(page) {
                                if let target = URL(string: "#"+page.lowercased(), relativeTo: url) {
                                    dashboard = Dashboard(url: target.absoluteURL)
                                }
                            }.frame(maxWidth: .infinity, minHeight: 44)
                        }
                    }.font(.subheadline.weight(.medium))
                }
            } else if central.connection == .connecting {
                ProgressView("Connecting…")
            } else if !connected {
                Text("Disconnected").badgeStyle(.red)
                Button("Reconnect") { central.reconnect() }.primaryAction()
            } else {
                Button("Read speaker status") { central.refreshStatus() }
            }
            if central.connection != .available {
                Button(connected ? "Disconnect" : "Cancel") { central.disconnect() }
                    .font(.subheadline).tint(.primary).frame(minHeight: 44)
            }
        }.frame(maxWidth: .infinity).panel()
    }

    @ViewBuilder private func pills(_ status: SpeakerStatus) -> some View {
        Label(status.wifiConnected ? status.wifiSSID ?? "Online" : "Offline", systemImage: "wifi")
            .badgeStyle(status.wifiConnected ? .ice : .secondary).accessibilityHint("Wi-Fi")
        Label(status.vpnLabel, systemImage: "house").badgeStyle(status.vpnConnected ? .ice : .secondary)
            .accessibilityHint("Home VPN")
    }

    private var networks: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Nearby Wi-Fi").font(.headline)
                Spacer()
                if central.scanningWiFi { ProgressView().controlSize(.small) }
                Button("Refresh") { central.scanWiFi() }.font(.subheadline)
                    .disabled(central.scanningWiFi || central.provisioning)
            }.padding(.bottom, 12)
            ForEach(central.networks) { network in
                Divider()
                Button { choice = NetworkChoice(network: network) } label: {
                    HStack {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(network.ssid)
                            HStack {
                                if network.ssid == status?.wifiSSID && status?.wifiConnected == true {
                                    Text("Current").badgeStyle()
                                }
                                if let saved = network.saved {
                                    Text(saved == .primary ? "Primary" : "Saved Fallback").badgeStyle(.secondary)
                                }
                            }
                        }
                        Spacer()
                        if network.security != .open { Image(systemName: "lock.fill").font(.caption).foregroundStyle(.secondary) }
                        SignalBars(rssi: network.rssi)
                    }.padding(.vertical, 12).contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
            Divider()
            Button { choice = NetworkChoice() } label: {
                Label("Join Other Network…", systemImage: "plus").frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 16)
            }
        }.panel()
    }

    private var travel: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Quick Travel Presets").font(.headline)
                Spacer()
                Button { help = true } label: { Image(systemName: "questionmark.circle").accessibilityLabel("Hotspot help") }
            }
            if let problem = store.problem { Text(problem).font(.footnote).foregroundStyle(.red) }
            ForEach(store.presets) { preset in
                Divider()
                HStack {
                    Button {
                        choice = NetworkChoice(preset: preset)
                    } label: {
                        Label(preset.ssid, systemImage: "personalhotspot").frame(maxWidth: .infinity, alignment: .leading)
                    }.disabled(!connected || central.provisioning)
                    Button { removing = preset } label: {
                        Image(systemName: "trash").accessibilityLabel("Remove \(preset.ssid)")
                    }.tint(.secondary)
                }.frame(minHeight: 44)
            }
            Button { choice = NetworkChoice(saveOnly: true) } label: {
                Label("Save a hotspot or network", systemImage: "plus")
            }
            Text("Tap a preset to join as a fallback. Presets stay in this iPhone’s Keychain.")
                .font(.footnote).foregroundStyle(.secondary)
        }.panel()
    }
}

struct UnlockNotice: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("Unlock Wi-Fi Setup", systemImage: "lock").font(.headline)
                Spacer()
                ProgressView().controlSize(.small).accessibilityLabel("Waiting for unlock")
            }
            Text("Hold the Mic Mute button on the speaker for 3 seconds to unlock Wi-Fi setup.")
                .font(.subheadline).foregroundStyle(.secondary)
        }.panel()
    }
}

private struct Details: View {
    let status: SpeakerStatus
    var body: some View {
        DisclosureGroup("Network Details") {
            detail("IP address", status.ip)
            detail("VPN address", status.vpnAddress)
            detail("WireGuard enabled", status.vpnEnabled ? "Yes" : "No")
            detail("Gate reason", status.gateReason.rawValue.replacingOccurrences(of: "_", with: " ").capitalized)
        }.panel()
    }
    private func detail(_ label: String, _ value: String?) -> some View {
        HStack {
            Text(label).foregroundStyle(.secondary)
            Spacer()
            Text(value ?? "—").textSelection(.enabled)
        }.font(.footnote).padding(.top, 10)
    }
}

extension SpeakerSetupView {
    fileprivate func rememberSpeaker() {
        guard let status, let url = status.dashboardURL, let host = SpeakerAddress.host(of: url) else { return }
        SavedSpeakers.shared.upsert(host: host, name: status.deviceName)
        SpeakerShare.remember(url: url, name: status.deviceName)
    }
}
