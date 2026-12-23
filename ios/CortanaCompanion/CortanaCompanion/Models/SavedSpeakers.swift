import Foundation
import WidgetKit

struct SavedSpeaker: Codable, Identifiable, Equatable {
    var id: String { host }
    var host: String
    var name: String
    var nickname: String?

    var displayName: String {
        let custom = nickname?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return custom.isEmpty ? name : custom
    }

    var url: URL? { SpeakerAddress.parse(host) }
}

enum SpeakerShare {
    static let suite = "group.com.cortanasghost.companion"
    static let lastURL = "lastSpeaker"
    static let lastName = "lastSpeakerName"

    static var defaults: UserDefaults {
        UserDefaults(suiteName: suite) ?? .standard
    }

    static func remember(url: URL, name: String) {
        let host = SpeakerAddress.host(of: url) ?? url.absoluteString
        defaults.set(url.absoluteString, forKey: lastURL)
        defaults.set(name, forKey: lastName)
        UserDefaults.standard.set(url.absoluteString, forKey: lastURL)
        UserDefaults.standard.set(name, forKey: lastName)
        WidgetCenter.shared.reloadAllTimelines()
    }

    static var lastSpeakerURL: String {
        defaults.string(forKey: lastURL) ?? UserDefaults.standard.string(forKey: lastURL) ?? ""
    }

    static var lastSpeakerName: String {
        let shared = defaults.string(forKey: lastName) ?? UserDefaults.standard.string(forKey: lastName) ?? ""
        return shared.isEmpty ? "Cortana" : shared
    }
}

@MainActor
final class SavedSpeakers: ObservableObject {
    static let shared = SavedSpeakers()
    @Published private(set) var speakers: [SavedSpeaker] = []
    @Published var reachability: [String: Reachability] = [:]

    enum Reachability: Equatable { case unknown, checking, online, offline }

    private let defaultsKey = "savedSpeakers"
    private let store: UserDefaults

    init(store: UserDefaults = .standard) {
        self.store = store
        load()
    }

    func load() {
        guard let data = store.data(forKey: defaultsKey),
              let decoded = try? JSONDecoder().decode([SavedSpeaker].self, from: data) else {
            speakers = []
            return
        }
        speakers = decoded
    }

    func upsert(host: String, name: String, nickname: String? = nil) {
        guard let url = SpeakerAddress.parse(host), let parsed = SpeakerAddress.host(of: url) else { return }
        var next = speakers.filter { $0.host != parsed }
        let existing = speakers.first { $0.host == parsed }
        let speaker = SavedSpeaker(
            host: parsed,
            name: name.isEmpty ? (existing?.name ?? parsed) : name,
            nickname: nickname ?? existing?.nickname
        )
        next.insert(speaker, at: 0)
        speakers = next
        persist()
    }

    func rename(_ speaker: SavedSpeaker, nickname: String) {
        guard let index = speakers.firstIndex(where: { $0.host == speaker.host }) else { return }
        speakers[index].nickname = nickname
        persist()
    }

    func remove(_ speaker: SavedSpeaker) {
        speakers.removeAll { $0.host == speaker.host }
        reachability[speaker.host] = nil
        persist()
    }

    func refreshReachability() {
        for speaker in speakers {
            reachability[speaker.host] = .checking
            guard let url = speaker.url else {
                reachability[speaker.host] = .offline
                continue
            }
            Task { await probe(speaker.host, url: url) }
        }
    }

    private func probe(_ host: String, url: URL) async {
        await SpeakerTrust.shared.prepare(host: host)
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 6)
        request.httpMethod = "GET"
        do {
            let (_, response) = try await SpeakerTrust.session.data(for: request)
            let code = (response as? HTTPURLResponse)?.statusCode ?? 0
            reachability[host] = (200..<500).contains(code) ? .online : .offline
        } catch {
            reachability[host] = .offline
        }
    }

    private func persist() {
        if let data = try? JSONEncoder().encode(speakers) {
            store.set(data, forKey: defaultsKey)
        }
    }
}
