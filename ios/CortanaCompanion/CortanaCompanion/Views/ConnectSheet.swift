import SwiftUI

struct ConnectSheet: View {
    @EnvironmentObject private var central: SpeakerCentral
    @Environment(\.dismiss) private var dismiss
    let choice: NetworkChoice
    @ObservedObject var store: KeychainStore
    @State private var ssid = ""
    @State private var password = ""
    @State private var secured = true
    @State private var reveal = false
    @State private var save = false
    @State private var mode = ProvisionMode.fallback
    @State private var submitted = false
    @State private var started = false

    private var unlocked: Bool { central.connection == .connected && central.status?.provisioningAllowed == true }
    private var valid: Bool {
        (1...32).contains(ssid.utf8.count) && (!secured || !password.isEmpty)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    if submitted {
                        ProvisionProgress(ssid: ssid, retry: send) {
                            submitted = false
                            reveal = false
                        }
                    } else {
                        fields
                        if !choice.saveOnly {
                            option(.fallback, "Travel / Fallback", "Use when away from home", "suitcase")
                            option(.primary, "Primary", "Make this the main Wi-Fi and keep home Wi-Fi as fallback.", "house")
                            Toggle("Save in iPhone Keychain for 1-tap travel setup", isOn: $save)
                                .font(.subheadline).tint(.ice)
                            if !unlocked {
                                if central.connection == .connected { UnlockNotice() }
                                else { Text("Reconnect to your speaker to join.") }
                            }
                        }
                        if let problem = store.problem { Text(problem).foregroundStyle(.red) }
                        Button(action: send) {
                            Text(choice.saveOnly ? "Save Preset" : "Connect").frame(maxWidth: .infinity)
                        }.primaryAction().disabled(!valid || (!choice.saveOnly && (!unlocked || central.provisioning)))
                    }
                }.padding()
            }.background(Color.ink.ignoresSafeArea())
                .navigationTitle(choice.saveOnly ? "Travel preset" : "Connect to Wi-Fi")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    if !submitted || !central.provisioning {
                        Button(submitted ? "Done" : "Cancel") { dismiss() }
                    }
                }
        }.interactiveDismissDisabled(submitted && central.provisioning)
            .onAppear {
                guard !started else { return }
                started = true
                ssid = choice.network?.ssid ?? choice.preset?.ssid ?? ""
                password = choice.preset?.password ?? ""
                secured = choice.network.map { $0.security != .open } ?? choice.preset.map { !$0.password.isEmpty } ?? true
                if choice.preset != nil && unlocked { send() }
            }
            .onChange(of: central.result?.status) { state in
                if submitted && state == .connected && central.result?.ssid == ssid {
                    saveAcceptedNetwork()
                }
            }
            .onDisappear { password = "" }
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let network = choice.network {
                Text(network.ssid).font(.system(.title, design: .serif))
                Text(network.security.rawValue.uppercased()).badgeStyle()
            } else {
                TextField("Network or hotspot name", text: $ssid)
                Divider()
                Toggle("Password required", isOn: $secured).tint(.ice)
            }
            if ssid.utf8.count > 32 { Text("Network names can use up to 32 bytes.").font(.caption) }
            if secured {
                Divider()
                HStack {
                    if reveal { TextField("Password", text: $password).privacySensitive() }
                    else { SecureField("Password", text: $password) }
                    Button { reveal.toggle() } label: {
                        Image(systemName: reveal ? "eye.slash" : "eye")
                            .accessibilityLabel(reveal ? "Hide password" : "Show password")
                    }
                }
            }
        }.textInputAutocapitalization(.never).autocorrectionDisabled().panel()
    }

    private func option(_ value: ProvisionMode, _ title: String, _ note: String, _ icon: String) -> some View {
        Button { withAnimation { mode = value } } label: {
            HStack(spacing: 14) {
                Image(systemName: icon)
                VStack(alignment: .leading, spacing: 5) {
                    Text(title).font(.headline)
                    Text(note).font(.footnote).foregroundStyle(.secondary)
                }
                Spacer()
                Image(systemName: mode == value ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(mode == value ? Color.ice : .secondary)
            }.panel().overlay(RoundedRectangle(cornerRadius: 24).stroke(mode == value ? Color.ice : .clear))
        }.buttonStyle(.plain).accessibilityAddTraits(mode == value ? .isSelected : [])
    }

    private func send() {
        guard valid else { return }
        let preset = TravelPreset(ssid: ssid, password: secured ? password : "")
        if choice.saveOnly {
            if store.store(preset) { dismiss() }
            return
        }
        guard unlocked, !central.provisioning else { return }
        submitted = true
        central.provision(ssid: ssid, password: preset.password, mode: mode)
    }

    // Only persist a password the speaker accepted.
    private func saveAcceptedNetwork() {
        if save { store.store(TravelPreset(ssid: ssid, password: secured ? password : "")) }
    }
}

struct HotspotHelp: View {
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    Text("1. In Settings › Personal Hotspot, turn on Allow Others to Join.")
                    Text("2. Turn on Maximize Compatibility if your speaker needs 2.4 GHz.")
                    Text("3. Save a preset with your iPhone’s name from Settings › General › About and the Wi-Fi password shown in Personal Hotspot.")
                    Text("4. Unlock setup on the speaker and tap the preset to join.")
                }.panel().padding()
            }.background(Color.ink.ignoresSafeArea()).navigationTitle("Personal Hotspot")
                .toolbar { Button("Done") { dismiss() } }
        }
    }
}
