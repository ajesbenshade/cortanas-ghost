import SwiftUI
import UniformTypeIdentifiers

struct SpeakerControls: View {
    @StateObject private var live: LiveSpeaker
    @State private var token = ""
    @State private var group = ""
    @State private var gain = 0.0
    @State private var frequency = 1000
    @State private var brightness = 65.0
    @State private var confirm = false
    @State private var confirmGroup = false
    @State private var confirmTrust = false
    @State private var schedule = false
    @State private var file = false
    @State private var uploading = false
    @State private var uploadStatus = ""
    @State private var reactive = false
    @State private var lastPulse = Date.distantPast
    @State private var showTokenHint = false
    init(url: URL) { _live = StateObject(wrappedValue: LiveSpeaker(url)) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                if live.paired {
                    playback
                    calibration
                    sound
                    lights
                    groups
                    Button("Timers, alarms and reminders") { schedule = true }.panel()
                        .sheet(isPresented: $schedule) { NavigationStack { SpeakerSchedule() } }
                    firmware
                    Button("Forget speaker access", role: .destructive) { live.forget() }
                } else {
                    connectionCard
                }
            }.padding()
        }.background(Color.ink.ignoresSafeArea()).navigationTitle(SpeakerShare.lastSpeakerName == "Cortana" ? "Speaker controls" : SpeakerShare.lastSpeakerName)
            .onAppear { live.open() }.onDisappear { live.disconnect() }
            .confirmationDialog("Play 18 test tones and apply the measured correction?", isPresented: $confirm, titleVisibility: .visible) {
                Button("Play tones") { live.send("RoomCalibration","start") }
            }
            .confirmationDialog("Trust this speaker’s new certificate?", isPresented: $confirmTrust, titleVisibility: .visible) {
                Button("Trust New Certificate") { live.trustNewCertificate() }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("This replaces the pinned Invoke Local CA for \(live.hostLabel). Use this after a firmware flash or factory reset.")
            }
            .confirmationDialog("Grouping syncs playback across speakers and overrides independent operation. Enable?", isPresented: $confirmGroup, titleVisibility: .visible) {
                Button("Enable grouping") {
                    live.send("SetGroupName", group)
                    live.send("SetGroupEnabled", true)
                }
                Button("Keep standalone", role: .cancel) {}
            }
    }

    private var connectionCard: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(live.base.host ?? "Speaker").font(.headline)
            Text(live.feedback)
            if live.connecting { ProgressView("Connecting…") }
            if live.issue == .certificateChanged {
                Button("Trust New Certificate") { confirmTrust = true }.primaryAction()
                Button("Cancel") { live.disconnect(); live.feedback = "Certificate unchanged." }
            } else if live.issue != nil && live.issue != .needsToken {
                Button("Retry") { live.retry() }.primaryAction()
            }
            SecureField("Administrator token", text: $token)
                .textInputAutocapitalization(.never).autocorrectionDisabled()
            Button("Connect") { live.open(token); token = "" }.primaryAction()
                .disabled(live.connecting)
            DisclosureGroup("Where to find it", isExpanded: $showTokenHint) {
                Text("The administrator token is issued during USB setup, or retrieved over the physical USB link for a migrated speaker. It is stored in this iPhone’s Keychain after a successful pair.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            Text("The app verifies the speaker’s own certificate automatically. Paired credentials stay in this iPhone’s Keychain.").font(.footnote)
        }.panel()
    }

    private var playback: some View {
        VStack(spacing: 14) {
            if let cover = live.cover {
                AsyncImage(url: cover) { image in image.resizable().scaledToFit() } placeholder: { ProgressView() }
                    .frame(height: 140).clipShape(RoundedRectangle(cornerRadius: 18))
            }
            Text(live.title.isEmpty ? "Now playing" : live.title).font(.system(.title2, design: .serif))
            if !live.artist.isEmpty { Text(live.artist).foregroundStyle(.secondary) }
            if live.bluetoothConnected {
                Text(live.bluetoothName.isEmpty ? "Bluetooth connected" : "Bluetooth · \(live.bluetoothName)")
                    .badgeStyle()
            }
            Picker("Source", selection: $live.source) {
                ForEach(["Music","Spotify","Bluetooth"], id: \.self) { Text($0) }
            }.pickerStyle(.segmented)
            HStack {
                Button { live.transport("previous") } label: {
                    Image(systemName: "backward.end.fill").frame(maxWidth: .infinity, minHeight: 44)
                        .accessibilityLabel("previous")
                }
                Button { live.togglePlayback() } label: {
                    Image(systemName: live.playing ? "pause.fill" : "play.fill")
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .accessibilityLabel(live.playing ? "pause" : "play")
                }
                Button { live.transport("next") } label: {
                    Image(systemName: "forward.end.fill").frame(maxWidth: .infinity, minHeight: 44)
                        .accessibilityLabel("next")
                }
            }
            if let volume = live.volume {
                HStack {
                    Text("Volume \(Int(volume))%").font(.caption)
                    Spacer()
                    Button { live.toggleMute() } label: {
                        Image(systemName: live.muted ? "mic.slash.fill" : "mic.fill")
                            .accessibilityLabel(live.muted ? "Unmute microphones" : "Mute microphones")
                    }
                }
                Slider(value: Binding(get: { live.volume ?? 0 }, set: { live.volume = $0 }), in: 0...100, step: 1) { editing in
                    if !editing { live.send("SetMasterVolume", Int(live.volume ?? 0)) }
                }.accessibilityLabel("Volume")
            }
        }.panel()
    }

    private var calibration: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("Room tuning", systemImage: "waveform").font(.headline)
            Text("Pause playback and leave any group. Unmute the microphones and set volume to 20–40%. Keep the room quiet for 16 seconds.").font(.subheadline)
            Text(live.room).foregroundStyle(Color.ice)
            if live.calibrating {
                ProgressView(value: live.calibrationProgress)
                    .tint(.ice)
                    .accessibilityLabel("Room calibration progress")
            } else if live.flatResponse {
                Text("Flat response").badgeStyle()
            } else if live.gains.count == 9 {
                Text("Correction saved").badgeStyle(.secondary)
            }
            if live.gains.count == 9 {
                HStack(alignment: .top, spacing: 2) {
                    ForEach(0..<9) { i in
                        VStack {
                            Text(String([80,100,125,160,200,250,315,400,500][i]))
                            Capsule().fill(Color.ice).frame(height: 2 + CGFloat(abs(live.gains[i])))
                            Text(String(format: "%.1f", Double(live.gains[i])/10))
                        }.frame(maxWidth: .infinity)
                    }
                }.font(.caption2).minimumScaleFactor(0.7)
                Text("Frequency in Hz · Correction in dB").font(.caption).foregroundStyle(.secondary)
            }
            Button("Calibrate room") { confirm = true }.primaryAction()
                .disabled(live.calibrating)
            HStack(spacing: 24) {
                Button("Stop") { live.send("RoomCalibration","stop") }.disabled(!live.calibrating)
                Button("Undo") { live.send("RoomCalibration","undo") }.disabled(live.calibrating)
                Button("Reset") { live.send("RoomCalibration","reset") }.disabled(live.calibrating)
            }
        }.panel()
    }

    private var sound: some View {
        DisclosureGroup("Sound profile and EQ") {
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 10) {
                ForEach(["Music","Podcast","Cinema","Night"], id: \.self) { name in
                    Button(name) {
                        live.profile = name
                        live.send("SetListeningProfile", name)
                    }
                    .pill(active: live.profile == name)
                }
            }
            Picker("Frequency", selection: $frequency) {
                ForEach([60,120,250,500,1000,2000,4000,8000,12000,16000], id: \.self) { Text("\($0) Hz") }
            }
            Text("\(Int(gain)) dB")
            Slider(value: $gain, in: -8...4, step: 1)
            Button("Apply EQ band") {
                let index = [60,120,250,500,1000,2000,4000,8000,12000,16000].firstIndex(of: frequency) ?? 4
                live.send("SetEqBand",["band":index,"config":["freq_hz":frequency,"gain_cb":Int(gain*10),"q_x10":10,"filter_type":"Peak"] as [String: Any]] as [String: Any])
                live.send("SetEqEnabled",true)
            }
        }.panel()
    }

    private var lights: some View {
        DisclosureGroup("Lighting") {
            Slider(value: $brightness, in: 0...100, step: 1).accessibilityLabel("Brightness")
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 10) {
                ForEach(["Ocean","Sunset","Moonlight","Off"], id: \.self) { scene in
                    Button(scene) {
                        reactive = false
                        live.lighting = scene
                        let b = Int(brightness)
                        if scene == "Off" { live.send("SetLed",["kind":"Off"]) }
                        else { live.send("SetLed",["kind":"Breathe","r":scene == "Ocean" ? 0 : 2*b,"g":b,"b":scene == "Sunset" ? 0 : 2*b,"period_ms":3200] as [String:Any]) }
                    }
                    .pill(active: live.lighting == scene)
                }
            }
            Toggle("Follow music while open", isOn: $reactive).onChange(of: live.level) { level in
                guard reactive, Date().timeIntervalSince(lastPulse) > 0.18 else { return }
                lastPulse = Date()
                let n = Int(min(1,max(0,level*6))*brightness)
                live.send("SetLed",["kind":"Solid","r":0,"g":n,"b":2*n] as [String:Any])
            }
        }.panel()
    }

    private var groups: some View {
        DisclosureGroup("Advanced") {
            HStack {
                Text("Stereo and groups")
                Spacer()
                Text(live.grouped ? "Grouped" : "Standalone").badgeStyle(live.grouped ? .orange : .ice)
            }
            Text("Cortana White and Cortana Black stay independent unless you explicitly enable grouping.")
                .font(.footnote).foregroundStyle(.secondary)
            TextField("Group name", text: $group).padding(.vertical)
            Button("Join group") { confirmGroup = true }.disabled(group.isEmpty || live.grouped)
            ForEach(["Left","Stereo","Right"], id: \.self) { side in
                Button(side) { live.send("SetGroupChannel",side.lowercased()) }.padding(6)
                    .disabled(!live.grouped)
            }
            Button("Leave group") { live.send("SetGroupEnabled", false) }.disabled(!live.grouped)
        }.panel()
    }

    private var firmware: some View {
        DisclosureGroup("Firmware update") {
            Text("Choose a signed speaker package. The speaker restarts after verification.").font(.footnote)
            if uploading { ProgressView("Uploading and verifying…") }
            Text(uploadStatus)
            Button("Select and install package") { file = true }.disabled(uploading)
                .fileImporter(isPresented: $file, allowedContentTypes: [.data]) { result in
                    guard let url = try? result.get(), url.pathExtension == "encorepkg", let token = live.token else {
                        uploadStatus = "Choose an .encorepkg file."; return
                    }
                    Task {
                        uploading = true
                        let access = url.startAccessingSecurityScopedResource()
                        defer { uploading = false; if access { url.stopAccessingSecurityScopedResource() } }
                        do {
                            var req = URLRequest(url: live.base.appendingPathComponent("api/update"))
                            req.httpMethod = "POST"
                            req.timeoutInterval = 60
                            req.setValue("Bearer "+token, forHTTPHeaderField: "Authorization")
                            let (_, response) = try await SpeakerTrust.session.upload(for: req, fromFile: url)
                            uploadStatus = (200..<300).contains((response as? HTTPURLResponse)?.statusCode ?? 0) ? "Verified. Reconnect after restart." : "Update rejected. Check signature and version."
                        } catch { uploadStatus = error.localizedDescription }
                    }
                }
        }.panel()
    }
}

private extension View {
    func pill(active: Bool) -> some View {
        font(.subheadline.weight(.medium))
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(active ? Color.ice.opacity(0.22) : Color.primary.opacity(0.06), in: Capsule())
            .overlay(Capsule().stroke(active ? Color.ice : Color.primary.opacity(0.08)))
            .foregroundStyle(active ? Color.ice : Color.primary)
    }
}
