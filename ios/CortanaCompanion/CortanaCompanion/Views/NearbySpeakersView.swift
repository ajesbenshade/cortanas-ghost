import CoreBluetooth
import SwiftUI

struct NearbySpeakersView: View {
    @EnvironmentObject private var central: SpeakerCentral
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ObservedObject private var saved = SavedSpeakers.shared
    @State private var showSetup = false
    @StateObject private var store = KeychainStore()
    @State private var savePreset = false
    @State private var byAddress = false
    @State private var showHint = false
    @State private var pulse = false
    @State private var search = UUID()
    @State private var controls: URL?

    private var scanning: Bool { central.bluetoothState == .poweredOn }
    private var waiting: Bool { scanning && central.speakers.isEmpty }

    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                mySpeakers
                nearby
                Button { byAddress = true } label: {
                    Label("Add a speaker by address", systemImage: "globe").font(.subheadline).padding(.vertical, 12)
                }
                Button { savePreset = true } label: {
                    Label("Save a travel preset", systemImage: "suitcase").font(.subheadline)
                }
            }.padding(.bottom, 32).frame(maxWidth: 600)
        }.background(Color.ink.ignoresSafeArea())
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                Text("CORTANA").font(.caption.weight(.semibold)).tracking(3).fixedSize()
            }
            ToolbarItem(placement: .primaryAction) {
                Button("Rescan", action: restart).disabled(!scanning)
            }
        }
        .refreshable { restart(); saved.refreshReachability() }
        .task {
            saved.load()
            saved.refreshReachability()
        }
        .task(id: waiting ? search : nil) {
            showHint = false
            guard waiting else { return }
            do { try await Task.sleep(for: .seconds(6)) } catch { return }
            withAnimation { showHint = true }
        }
        .navigationDestination(isPresented: $showSetup) { SpeakerSetupView() }
        .navigationDestination(isPresented: Binding(get: { controls != nil }, set: { if !$0 { controls = nil } })) {
            if let controls { SpeakerControls(url: controls) }
        }
        .sheet(isPresented: $savePreset) { ConnectSheet(choice: NetworkChoice(saveOnly: true), store: store) }
        .sheet(isPresented: $byAddress) { AddressSheet() }
    }

    private var mySpeakers: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("My Speakers").font(.system(.title2, design: .serif)).padding(.horizontal)
            if saved.speakers.isEmpty {
                Text("Save Cortana White or Cortana Black by address, or pair after Bluetooth setup. Each speaker stays independent.")
                    .font(.subheadline).foregroundStyle(.secondary).padding(.horizontal)
            }
            ForEach(saved.speakers) { speaker in
                Button {
                    if let url = speaker.url {
                        SpeakerShare.remember(url: url, name: speaker.displayName)
                        controls = url
                    }
                } label: {
                    HStack(spacing: 16) {
                        Invoke(name: speaker.displayName, height: 68)
                        VStack(alignment: .leading, spacing: 7) {
                            Text(speaker.displayName).font(.headline)
                            Text(speaker.host).font(.caption).foregroundStyle(.secondary)
                            Text(statusLabel(speaker)).badgeStyle(statusColor(speaker))
                        }
                        Spacer()
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(.secondary)
                    }.panel()
                }.buttonStyle(.plain).padding(.horizontal)
                .contextMenu {
                    Button("Remove from My Speakers", role: .destructive) { saved.remove(speaker) }
                }
            }
        }
    }

    private var nearby: some View {
        VStack(spacing: 18) {
            if scanning {
                ZStack {
                    Landscape()
                    ForEach(0..<3) { i in
                        Circle().stroke(Color.ice.opacity(0.35 - Double(i)*0.1))
                            .frame(width: CGFloat(112 + i*44))
                            .scaleEffect(pulse && waiting && !reduceMotion ? 1.12 : 1)
                    }
                    Invoke(name: "Black", height: 134)
                        .shadow(color: .ice.opacity(0.28), radius: 24)
                }.frame(height: 228)
                .onAppear {
                    withAnimation(.easeInOut(duration: 2.6).repeatForever()) { pulse = true }
                }
                Text(waiting ? "Finding speakers…" : "Nearby (Bluetooth)")
                    .font(.system(.title2, design: .serif)).multilineTextAlignment(.center)
                if showHint && waiting {
                    VStack(spacing: 14) {
                        Text("Make sure your speaker is powered on and within Bluetooth range.")
                            .multilineTextAlignment(.center).foregroundStyle(.secondary)
                        Button("Rescan", action: restart).primaryAction()
                    }.frame(maxWidth: .infinity).panel().padding(.horizontal)
                }
                ForEach(central.speakers) { speaker in
                    Button {
                        if speaker.connection == .available { central.connect(speaker.id) }
                        showSetup = true
                    } label: {
                        HStack(spacing: 16) {
                            Invoke(name: speaker.name, height: 68)
                            VStack(alignment: .leading, spacing: 7) {
                                Text(speaker.name).font(.headline)
                                Text(speaker.connection == .available ? "Nearby" :
                                    speaker.connection == .connecting ? "Connecting…" : "Connected")
                                    .badgeStyle(speaker.connection == .available ? .secondary : .ice)
                            }
                            Spacer()
                            SignalBars(rssi: speaker.rssi)
                            Image(systemName: "chevron.right").font(.caption).foregroundStyle(.secondary)
                        }.panel()
                    }.buttonStyle(.plain).padding(.horizontal)
                }
            } else {
                VStack(spacing: 18) {
                    Image(systemName: "antenna.radiowaves.left.and.right.slash").font(.largeTitle).foregroundStyle(Color.ice)
                    Text(bluetoothMessage).font(.title3).multilineTextAlignment(.center)
                    if [.poweredOff, .unauthorized].contains(central.bluetoothState),
                       let url = URL(string: UIApplication.openSettingsURLString) {
                        Link("Open Settings", destination: url).primaryAction()
                    }
                }.frame(maxWidth: .infinity).panel(28).padding()
            }
        }
    }

    private func restart() { search = UUID(); central.rescan() }

    private func statusLabel(_ speaker: SavedSpeaker) -> String {
        switch saved.reachability[speaker.host] ?? .unknown {
        case .unknown: return "Saved"
        case .checking: return "Checking…"
        case .online: return "Online"
        case .offline: return "Unreachable"
        }
    }

    private func statusColor(_ speaker: SavedSpeaker) -> Color {
        switch saved.reachability[speaker.host] ?? .unknown {
        case .online: return .ice
        case .offline: return .red
        default: return .secondary
        }
    }

    private var bluetoothMessage: String {
        switch central.bluetoothState {
        case .poweredOff: return "Turn on Bluetooth in Settings to find your speakers."
        case .unauthorized: return "Allow Bluetooth access in Settings to find your speakers."
        case .unsupported: return "Bluetooth Low Energy is unavailable on this device."
        case .resetting: return "Bluetooth is restarting."
        default: return "Waiting for Bluetooth…"
        }
    }
}
