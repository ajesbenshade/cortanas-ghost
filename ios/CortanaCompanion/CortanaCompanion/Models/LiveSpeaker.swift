import Foundation

@MainActor
final class LiveSpeaker: ObservableObject {
    @Published var paired = false
    @Published var feedback = "Connect over your trusted speaker network."
    @Published var room = "Ready"
    @Published var gains: [Int] = []
    @Published var volume: Double?
    @Published var source = "Music"
    @Published var title = ""
    @Published var artist = ""
    @Published var cover: URL?
    @Published var level = 0.0
    private var socket: URLSessionWebSocketTask?
    private var reader: Task<Void, Never>?
    private let credentials = KeychainStore(service: "com.cortanasghost.companion.access")
    let base: URL

    init(_ url: URL) { base = url }
    var token: String? { credentials.presets.first { $0.ssid == base.absoluteString }?.password }

    func disconnect() {
        reader?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        paired = false
    }

    func open(_ entered: String = "") {
        disconnect()
        let key = entered.isEmpty ? token ?? "" : entered.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else { feedback = "Pair with the token from USB setup."; return }
        guard var parts = URLComponents(url: base, resolvingAgainstBaseURL: false), parts.scheme == "https" else { return }
        parts.scheme = "wss"
        parts.path = "/ws"
        guard let url = parts.url else { return }
        let task = SpeakerTrust.session.webSocketTask(with: url)
        socket = task
        feedback = "Connecting…"
        task.resume()
        reader = Task { [weak self] in
            do {
                let auth = try JSONSerialization.data(withJSONObject: ["type":"encore-admin-auth","token":key])
                try await task.send(.string(String(decoding: auth, as: UTF8.self)))
                while !Task.isCancelled {
                    let message = try await task.receive()
                    guard let self, self.socket === task else { return }
                    guard case .string(let text) = message, let packet = try JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { continue }
                    if packet["type"] as? String == "Access" {
                        self.paired = packet["data"] as? Bool == true
                        guard self.paired else { self.disconnect(); self.feedback = "Pairing rejected. Check your speaker token."; return }
                        if !entered.isEmpty { self.credentials.store(TravelPreset(ssid: self.base.absoluteString, password: key)) }
                        UserDefaults.standard.set(self.base.absoluteString, forKey: "lastSpeaker")
                        self.feedback = self.credentials.problem ?? "Connected"
                        self.send("RoomCalibration", "status")
                        self.send("RequestConfig")
                        self.send("RequestAudioState")
                        self.send("RequestGroupStatus")
                    } else { self.receive(packet) }
                }
            } catch {
                guard let self, self.socket === task else { return }
                self.disconnect()
                self.feedback = error.localizedDescription
            }
        }
    }

    func forget() {
        disconnect()
        if let key = token { credentials.store(TravelPreset(ssid: base.absoluteString, password: key), remove: true) }
        if UserDefaults.standard.string(forKey: "lastSpeaker") == base.absoluteString {
            UserDefaults.standard.removeObject(forKey: "lastSpeaker")
        }
        feedback = credentials.problem ?? "Access removed"
    }

    func receive(_ packet: [String: Any]) {
        let data = packet["data"] as? [String: Any] ?? [:]
        switch packet["type"] as? String {
        case "RoomStatus":
            room = packet["data"] as? String ?? "Ready"
            gains = packet["gains"] as? [Int] ?? []
        case "ConfigLoaded":
            if volume == nil { volume = data["master_volume"] as? Double }
        case "VolumeChanged":
            if data["source"] as? String == "System" { volume = data["level"] as? Double }
        case "AudioLevels": level = data["left_rms"] as? Double ?? 0
        case "MusicStatus", "SpotifyStatus", "BluetoothTrack", "TrackChanged":
            let track = data["track"] as? [String: Any] ?? data
            guard let song = track["title"] as? String, !song.isEmpty else { return }
            let kind = packet["type"] as? String
            source = kind == "MusicStatus" ? "Music" : kind == "BluetoothTrack" ? "Bluetooth" : "Spotify"
            title = song
            artist = track["artist"] as? String ?? ""
            let url = URL(string: track["cover_url"] as? String ?? "")
            cover = url?.scheme == "https" ? url : nil
        default: break
        }
    }

    func send(_ kind: String, _ value: Any? = nil) {
        guard paired, let socket else { return }
        var message: [String: Any] = ["type":kind]
        message["data"] = value
        guard let bytes = try? JSONSerialization.data(withJSONObject: message) else { return }
        Task {
            do { try await socket.send(.string(String(decoding: bytes, as: UTF8.self))) }
            catch { if self.socket === socket { disconnect(); feedback = error.localizedDescription } }
        }
    }

    func transport(_ action: String) {
        switch source {
        case "Spotify": send("SpotifyControl", ["kind": action.capitalized])
        case "Bluetooth": send("BluetoothControl", ["kind":"Transport","key":action == "previous" ? "prev" : action])
        default: send("MusicControl", ["action":action])
        }
    }
}
