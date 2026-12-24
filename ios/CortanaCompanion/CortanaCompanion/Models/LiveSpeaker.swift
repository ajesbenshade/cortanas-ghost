import Foundation

enum SpeakerIssue: Equatable {
    case needsToken
    case unreachable(String)
    case certificateChanged
    case certificateUnavailable
    case tokenRejected
    case other(String)

    var message: String {
        switch self {
        case .needsToken:
            return "Pair with the administrator token from USB setup."
        case .unreachable(let host):
            return "Can't reach \(host). Check that you're on home Wi-Fi or WireGuard."
        case .certificateChanged:
            return "This speaker's certificate changed (for example, after a firmware flash)."
        case .certificateUnavailable:
            return "Could not download this speaker's local certificate. Allow Local Network access and try again."
        case .tokenRejected:
            return "Token didn't match this speaker."
        case .other(let text):
            return text
        }
    }
}

@MainActor
final class LiveSpeaker: ObservableObject {
    @Published var paired = false
    @Published var connecting = false
    @Published var feedback = "Connect over your trusted speaker network."
    @Published var issue: SpeakerIssue?
    @Published var room = "Ready"
    @Published var gains: [Int] = []
    @Published var volume: Double?
    @Published var muted = false
    @Published var playing = false
    @Published var source = "Music"
    @Published var title = ""
    @Published var artist = ""
    @Published var cover: URL?
    @Published var level = 0.0
    @Published var profile = "Music"
    @Published var lighting = "Off"
    @Published var grouped = false
    @Published var groupRole = "standalone"
    @Published var bluetoothName = ""
    @Published var bluetoothConnected = false
    private var socket: URLSessionWebSocketTask?
    private var reader: Task<Void, Never>?
    private var watchdog: Task<Void, Never>?
    private let credentials = KeychainStore(service: "com.cortanasghost.companion.access")
    let base: URL

    init(_ url: URL) { base = url }
    var token: String? { credentials.presets.first { $0.ssid == base.absoluteString }?.password }
    var hostLabel: String { SpeakerAddress.host(of: base) ?? base.absoluteString }
    var calibrating: Bool {
        room.hasPrefix("Tone ") || room.hasPrefix("Listening")
    }
    var calibrationProgress: Double {
        if room.hasPrefix("Listening") { return 0.08 }
        if let match = room.range(of: #"Tone (\d+) of 18"#, options: .regularExpression) {
            let digits = room[match].split(separator: " ").dropFirst().first.flatMap { Int($0) } ?? 0
            return min(1, max(0.1, Double(digits) / 18.0))
        }
        return calibrating ? 0.2 : 0
    }
    var flatResponse: Bool { gains.count == 9 && gains.allSatisfy { $0 == 0 } && !calibrating }

    func disconnect() {
        watchdog?.cancel()
        reader?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        paired = false
        connecting = false
    }

    func retry() { open() }

    func trustNewCertificate() {
        if let host = SpeakerAddress.host(of: base) {
            SpeakerTrust.shared.resetPin(for: host, port: base.port ?? 443)
        }
        open()
    }

    func open(_ entered: String = "") {
        disconnect()
        issue = nil
        let key = entered.isEmpty ? token ?? "" : entered.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else {
            issue = .needsToken
            feedback = SpeakerIssue.needsToken.message
            return
        }
        guard var parts = URLComponents(url: base, resolvingAgainstBaseURL: false), parts.scheme == "https" else { return }
        parts.scheme = "wss"
        parts.path = "/ws"
        guard let url = parts.url else { return }
        connecting = true
        feedback = "Connecting…"
        let host = hostLabel
        reader = Task { [weak self] in
            await SpeakerTrust.shared.prepare(host: host)
            guard let self, !Task.isCancelled else { return }
            let task = SpeakerTrust.session.webSocketTask(with: url)
            self.socket = task
            task.resume()
            self.armWatchdog(for: task)
            do {
                let auth = try JSONSerialization.data(withJSONObject: ["type":"encore-admin-auth","token":key])
                try await task.send(.string(String(decoding: auth, as: UTF8.self)))
                while !Task.isCancelled {
                    let message = try await task.receive()
                    guard self.socket === task else { return }
                    guard case .string(let text) = message, let packet = try JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { continue }
                    if packet["type"] as? String == "Access" {
                        self.watchdog?.cancel()
                        self.paired = JSONValue.bool(packet["data"]) == true
                        self.connecting = false
                        guard self.paired else {
                            self.disconnect()
                            self.issue = .tokenRejected
                            self.feedback = SpeakerIssue.tokenRejected.message
                            return
                        }
                        if !entered.isEmpty { self.credentials.store(TravelPreset(ssid: self.base.absoluteString, password: key)) }
                        SpeakerShare.remember(url: self.base, name: self.hostLabel)
                        SavedSpeakers.shared.upsert(host: self.hostLabel, name: self.hostLabel)
                        self.issue = nil
                        self.feedback = self.credentials.problem ?? "Connected"
                        self.send("RoomCalibration", "status")
                        self.send("RequestConfig")
                        self.send("RequestAudioState")
                        self.send("RequestGroupStatus")
                        self.send("BluetoothControl", ["kind":"RequestStatus"])
                    } else { self.receive(packet) }
                }
            } catch {
                guard self.socket === task || self.connecting else { return }
                self.fail(error)
            }
        }
    }

    func forget() {
        disconnect()
        if let key = token { credentials.store(TravelPreset(ssid: base.absoluteString, password: key), remove: true) }
        if SpeakerShare.lastSpeakerURL == base.absoluteString {
            UserDefaults.standard.removeObject(forKey: "lastSpeaker")
            SpeakerShare.defaults.removeObject(forKey: SpeakerShare.lastURL)
        }
        issue = .needsToken
        feedback = credentials.problem ?? "Access removed"
    }

    func receive(_ packet: [String: Any]) {
        let data = JSONValue.dictionary(packet["data"]) ?? [:]
        switch packet["type"] as? String {
        case "RoomStatus":
            room = JSONValue.string(packet["data"]) ?? "Ready"
            gains = (packet["gains"] as? [Any])?.compactMap { JSONValue.int($0) } ?? []
        case "ConfigLoaded":
            if volume == nil { volume = JSONValue.double(data["master_volume"]) }
            if let name = JSONValue.string(data["device_name"]), !name.isEmpty {
                SpeakerShare.remember(url: base, name: name)
                SavedSpeakers.shared.upsert(host: hostLabel, name: name)
            }
            if JSONValue.bool(data["group_enabled"]) == true { grouped = true }
        case "VolumeChanged":
            if JSONValue.string(data["source"]) == "System" { volume = JSONValue.double(data["level"]) }
        case "AudioLevels":
            level = JSONValue.double(data["left_rms"]) ?? 0
        case "DspInfo":
            muted = JSONValue.bool(data["mic_muted"]) ?? muted
        case "GroupStatus":
            grouped = JSONValue.bool(data["enabled"]) ?? false
            groupRole = JSONValue.string(data["role"]) ?? (grouped ? "grouped" : "standalone")
        case "BluetoothStatus":
            bluetoothName = JSONValue.string(data["name"]) ?? ""
            bluetoothConnected = JSONValue.dictionary(data["connected"]) != nil
            if JSONValue.bool(data["playing"]) == true { playing = true; source = "Bluetooth" }
        case "MusicStatus":
            applyTrack(data, source: "Music", playing: JSONValue.bool(data["playing"]))
        case "SpotifyStatus":
            let track = JSONValue.dictionary(data["track"]) ?? [:]
            applyTrack(track, source: "Spotify", playing: JSONValue.bool(data["is_playing"]))
        case "BluetoothTrack", "TrackChanged":
            applyTrack(data, source: packet["type"] as? String == "BluetoothTrack" ? "Bluetooth" : source, playing: nil)
        case "LedStateChanged":
            if let kind = JSONValue.string(data["kind"]) { lighting = kind == "Off" ? "Off" : lighting }
        default: break
        }
    }

    func send(_ kind: String, _ value: Any? = nil) {
        guard paired, let socket else { return }
        var message: [String: Any] = ["type":kind]
        if let value { message["data"] = value }
        guard let bytes = try? JSONSerialization.data(withJSONObject: message) else { return }
        Task {
            do { try await socket.send(.string(String(decoding: bytes, as: UTF8.self))) }
            catch { if self.socket === socket { self.fail(error) } }
        }
    }

    func transport(_ action: String) {
        switch source {
        case "Spotify": send("SpotifyControl", ["kind": action.capitalized])
        case "Bluetooth": send("BluetoothControl", ["kind":"Transport","key":action == "previous" ? "prev" : action])
        default: send("MusicControl", ["action":action])
        }
        if action == "play" { playing = true }
        if action == "pause" { playing = false }
    }

    func togglePlayback() {
        transport(playing ? "pause" : "play")
    }

    func toggleMute() {
        muted.toggle()
        send("SetMicMute", muted)
    }

    private func applyTrack(_ track: [String: Any], source: String, playing: Bool?) {
        guard let song = JSONValue.string(track["title"]), !song.isEmpty else { return }
        self.source = source
        title = song
        artist = JSONValue.string(track["artist"]) ?? ""
        if let playing { self.playing = playing }
        let raw = JSONValue.string(track["cover_url"]) ?? ""
        let url = URL(string: raw)
        cover = (url?.scheme == "https" || url?.scheme == "http") ? url : nil
    }

    private func armWatchdog(for task: URLSessionWebSocketTask) {
        watchdog?.cancel()
        watchdog = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 12_000_000_000)
            guard let self, !Task.isCancelled, self.socket === task, !self.paired else { return }
            self.fail(URLError(.timedOut))
        }
    }

    private func fail(_ error: Error) {
        disconnect()
        let host = hostLabel
        if let trust = SpeakerTrust.shared.lastFailure(for: host) {
            switch trust {
            case .certificateChanged:
                issue = .certificateChanged
            case .certificateUnavailable:
                issue = .certificateUnavailable
            case .unreachable:
                issue = .unreachable(host)
            case .untrusted:
                issue = .other("This speaker presented a certificate that is not signed by its Invoke Local CA.")
            }
        } else if let urlError = error as? URLError {
            switch urlError.code {
            case .timedOut, .cannotConnectToHost, .cannotFindHost, .networkConnectionLost,
                 .notConnectedToInternet, .dnsLookupFailed, .internationalRoamingOff:
                issue = .unreachable(host)
            case .cancelled, .secureConnectionFailed, .serverCertificateUntrusted,
                 .serverCertificateHasBadDate, .serverCertificateHasUnknownRoot,
                 .clientCertificateRejected, .clientCertificateRequired:
                issue = SpeakerTrust.shared.lastFailure(for: host) == .certificateChanged
                    ? .certificateChanged
                    : .unreachable(host)
            default:
                issue = .other(urlError.localizedDescription)
            }
        } else {
            issue = .other(error.localizedDescription)
        }
        feedback = issue?.message ?? error.localizedDescription
    }
}
