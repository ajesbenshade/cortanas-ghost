import Foundation
import Darwin

extension SpeakerStatus {
    var vpnLabel: String {
        vpnConnected ? "WireGuard Up" : vpnEnabled && wifiConnected ? "Connecting" : "Off"
    }

    var dashboardURL: URL? {
        for address in [wifiConnected ? ip : nil, vpnConnected ? vpnAddress : nil] {
            guard let host = address?.components(separatedBy: "/").first else { continue }
            var v4 = in_addr()
            var v6 = in6_addr()
            if inet_pton(AF_INET, host, &v4) == 1 { return URL(string: "https://\(host)") }
            if inet_pton(AF_INET6, host, &v6) == 1 { return URL(string: "https://[\(host)]") }
        }
        return nil
    }
}

struct TravelPreset: Codable, Identifiable, Equatable {
    var id: String { ssid }
    let ssid: String
    let password: String
}

struct NetworkChoice: Identifiable {
    let id = UUID()
    var network: WiFiNetwork?
    var preset: TravelPreset?
    var saveOnly = false
}
