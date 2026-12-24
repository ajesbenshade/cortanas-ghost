import Foundation
import Darwin

enum SpeakerAddress {
    /// Accepts a bare host, IPv4, IPv6, `.local` name, or an https URL.
    static func parse(_ raw: String) -> URL? {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        if text.lowercased().hasPrefix("https://") {
            text = String(text.dropFirst(8))
        } else if text.contains("://") {
            return nil
        }
        if let slash = text.firstIndex(of: "/") { text = String(text[..<slash]) }
        guard !text.isEmpty, !text.contains("@"), !text.contains(" ") else { return nil }

        if text.hasPrefix("[") {
            guard let end = text.firstIndex(of: "]") else { return nil }
            let host = String(text[text.index(after: text.startIndex)..<end])
            var v6 = in6_addr()
            guard inet_pton(AF_INET6, host, &v6) == 1 else { return nil }
            return URL(string: "https://[\(host)]")
        }

        var v4 = in_addr()
        if inet_pton(AF_INET, text, &v4) == 1 { return URL(string: "https://\(text)") }

        var v6 = in6_addr()
        if inet_pton(AF_INET6, text, &v6) == 1 { return URL(string: "https://[\(text)]") }

        let host = text.lowercased()
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: ".-"))
        guard host.unicodeScalars.allSatisfy({ allowed.contains($0) }),
              host.contains(where: { $0.isLetter || $0.isNumber }),
              !host.hasPrefix("."), !host.hasSuffix("."), !host.contains("..") else { return nil }
        return URL(string: "https://\(host)")
    }

    static func host(of url: URL) -> String? {
        url.host?.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
    }
}

enum BridgeAddress {
    /// Voice bridge on `nasa` is HTTP on port 8765 unless a TLS terminator is named.
    static func parse(_ raw: String) -> URL? {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        let lowered = text.lowercased()
        let explicitHTTPS = lowered.hasPrefix("https://")
        let explicitHTTP = lowered.hasPrefix("http://")
        if explicitHTTPS { text = String(text.dropFirst(8)) }
        else if explicitHTTP { text = String(text.dropFirst(7)) }
        else if text.contains("://") { return nil }
        if let slash = text.firstIndex(of: "/") { text = String(text[..<slash]) }

        var host = text
        var port: Int?
        if host.hasPrefix("["), let end = host.firstIndex(of: "]") {
            let inside = String(host[host.index(after: host.startIndex)..<end])
            let rest = host[host.index(after: end)...]
            if rest.hasPrefix(":"), let value = Int(rest.dropFirst()) { port = value }
            host = inside
        } else if host.filter({ $0 == ":" }).count == 1, let colon = host.lastIndex(of: ":") {
            port = Int(host[host.index(after: colon)...])
            host = String(host[..<colon])
        }
        guard !host.isEmpty else { return nil }

        let local = SpeakerTrust.isSpeakerHost(host)
        let scheme: String
        if explicitHTTPS { scheme = "https" }
        else if explicitHTTP { scheme = "http" }
        else if local || port == 8765 { scheme = "http" }
        else { scheme = "https" }

        if scheme == "http" && !local { return nil }

        var parts = URLComponents()
        parts.scheme = scheme
        parts.host = host
        parts.port = port ?? (scheme == "http" && !explicitHTTP && !explicitHTTPS ? 8765 : nil)
        parts.path = "/v1/schedule"
        return parts.url
    }
}
