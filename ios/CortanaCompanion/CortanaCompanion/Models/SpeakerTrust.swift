import Foundation
import Security
import Darwin

enum TrustFailure: Equatable {
    case unreachable
    case certificateUnavailable
    case certificateChanged
    case untrusted
}

/// TLS trust for Cortana/Invoke speakers.
///
/// Each speaker serves a certificate signed by its own self-signed
/// "Invoke Local CA". The speaker does not send that CA during the TLS
/// handshake, and the certificate lists only the speaker's .local name, the
/// USB address and the setup access-point address, never its LAN or WireGuard
/// IP. So iOS rejects https://<ip> and wss://<ip>/ws under default trust.
///
/// This delegate fixes that only for speaker addresses:
/// - It applies only to private, link-local or .local hosts (LAN, WireGuard,
///   setup AP, USB). Every other host gets normal system trust evaluation.
/// - It trusts a connection only when the presented chain verifies against
///   that speaker's own Invoke Local CA, downloaded from the speaker's
///   http://<host>/ca.crt (the endpoint the firmware provides for this).
/// - The CA is pinned per host on first use. A later CA change is reported as
///   `certificateChanged` until the user confirms Trust New Certificate.
/// - Name matching is skipped only for these speaker hosts, because the
///   speaker certificate cannot list DHCP or VPN addresses. Signatures,
///   validity dates and the CA constraint are still checked.
final class SpeakerTrust: NSObject, URLSessionDelegate, URLSessionTaskDelegate, URLSessionWebSocketDelegate, @unchecked Sendable {
    static let shared = SpeakerTrust()

    /// Session for speaker REST and WebSocket connections.
    static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 30
        config.waitsForConnectivity = false
        config.httpCookieStorage = nil
        return URLSession(configuration: config, delegate: shared, delegateQueue: nil)
    }()

    /// Session for the voice bridge. The bridge is not an Invoke speaker, so
    /// LAN HTTPS uses system trust and local HTTP relies on ATS local networking.
    static let bridgeSession: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 20
        return URLSession(configuration: config)
    }()

    private let lock = NSLock()
    private var memory: [String: Data] = [:]
    private var failures: [String: TrustFailure] = [:]
    private let defaultsKey = "speakerCAPins"
    private let fetchLock = NSLock()
    private let fetchQueue = DispatchQueue(label: "CortanaCompanion.ca-fetch")

    // MARK: Host scoping

    /// True for addresses a speaker can answer on: RFC 1918, link-local,
    /// loopback, 100.64/10, IPv6 unique-local/link-local, and .local names.
    /// Public internet hosts return false.
    static func isSpeakerHost(_ rawHost: String?) -> Bool {
        guard var host = rawHost?.lowercased(), !host.isEmpty else { return false }
        if host.hasPrefix("["), host.hasSuffix("]") { host = String(host.dropFirst().dropLast()) }
        if let zone = host.firstIndex(of: "%") { host = String(host[..<zone]) }
        if host.hasSuffix(".local") || host.hasSuffix(".local.") { return true }

        var v4 = in_addr()
        if inet_pton(AF_INET, host, &v4) == 1 {
            let b = withUnsafeBytes(of: v4.s_addr) { Array($0) } // network byte order
            switch (b[0], b[1]) {
            case (10, _), (192, 168), (172, 16...31), (169, 254), (127, _), (100, 64...127):
                return true
            default:
                return false
            }
        }
        var v6 = in6_addr()
        if inet_pton(AF_INET6, host, &v6) == 1 {
            let b = withUnsafeBytes(of: v6) { Array($0) }
            if b[0] & 0xfe == 0xfc { return true }                              // fc00::/7
            if b[0] == 0xfe && b[1] & 0xc0 == 0x80 { return true }              // fe80::/10
            if b[..<15].allSatisfy({ $0 == 0 }) && b[15] == 1 { return true }   // ::1
            return false
        }
        return false
    }

    func lastFailure(for host: String?) -> TrustFailure? {
        guard let host else { return nil }
        lock.lock(); defer { lock.unlock() }
        return failures[host.lowercased()]
    }

    func clearFailure(for host: String?) {
        guard let host else { return }
        lock.lock(); defer { lock.unlock() }
        failures[host.lowercased()] = nil
    }

    func resetPin(for host: String, port: Int = 443) {
        let key = Self.pinKey(host: host, port: port)
        lock.lock(); defer { lock.unlock() }
        memory[key] = nil
        failures[host.lowercased()] = nil
        var pins = UserDefaults.standard.dictionary(forKey: defaultsKey) as? [String: Data] ?? [:]
        pins[key] = nil
        UserDefaults.standard.set(pins, forKey: defaultsKey)
    }

    /// Download and cache the speaker CA before the TLS handshake so the
    /// URLSession challenge path does not have to block on HTTP.
    func prepare(host: String) async {
        guard Self.isSpeakerHost(host) else { return }
        if pinnedCA(for: Self.pinKey(host: host, port: 443)) != nil { return }
        _ = await fetchCAAsync(host: host)
    }

    // MARK: Challenge handling

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        handle(challenge, completionHandler)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        handle(challenge, completionHandler)
    }

    func evaluate(_ challenge: URLAuthenticationChallenge,
                  completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        handle(challenge, completionHandler)
    }

    private func handle(_ challenge: URLAuthenticationChallenge,
                        _ completion: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = space.serverTrust else {
            completion(.performDefaultHandling, nil); return
        }
        let host = space.host
        guard Self.isSpeakerHost(host) else {
            completion(.performDefaultHandling, nil); return
        }
        guard let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate],
              let leaf = chain.first else {
            record(.untrusted, host: host)
            completion(.cancelAuthenticationChallenge, nil); return
        }

        let key = Self.pinKey(host: host, port: space.port)
        let pinned = pinnedCA(for: key)
        if let pinned, Self.verify(chain: chain, anchor: pinned) {
            clearFailure(for: host)
            completion(.useCredential, URLCredential(trust: trust)); return
        }

        // No pin yet, or the pinned CA no longer verifies: ask the speaker for its CA.
        guard let fetched = fetchCA(host: host) else {
            if lastFailure(for: host) != .unreachable {
                record(.certificateUnavailable, host: host)
            }
            completion(.cancelAuthenticationChallenge, nil); return
        }
        guard Self.isInvokeCA(fetched) else {
            record(.untrusted, host: host)
            completion(.cancelAuthenticationChallenge, nil); return
        }
        if let pinned {
            if Self.der(pinned) != Self.der(fetched), Self.verify(chain: chain, anchor: fetched) {
                record(.certificateChanged, host: host)
                completion(.cancelAuthenticationChallenge, nil); return
            }
            record(.untrusted, host: host)
            completion(.cancelAuthenticationChallenge, nil); return
        }
        guard Self.verify(chain: chain, anchor: fetched) else {
            // Fallback identities (build pair or throwaway) are self-signed and
            // not issued by the CA. Accept one only if it is self-signed, and
            // never store it as the pinned CA.
            if chain.count == 1, Self.isSelfSigned(leaf),
               Self.verify(chain: [leaf], anchor: leaf) {
                clearFailure(for: host)
                completion(.useCredential, URLCredential(trust: trust)); return
            }
            record(.untrusted, host: host)
            completion(.cancelAuthenticationChallenge, nil); return
        }
        store(ca: fetched, for: key)
        clearFailure(for: host)
        completion(.useCredential, URLCredential(trust: trust))
    }

    // MARK: Verification helpers

    static func der(_ certificate: SecCertificate) -> Data {
        SecCertificateCopyData(certificate) as Data
    }

    /// Verifies chain (leaf first) against anchor using the basic X.509 policy,
    /// which checks signatures, dates and CA constraints but not the name.
    static func verify(chain: [SecCertificate], anchor: SecCertificate) -> Bool {
        var trust: SecTrust?
        guard SecTrustCreateWithCertificates(chain as CFArray, SecPolicyCreateBasicX509(), &trust) == errSecSuccess,
              let trust else { return false }
        guard SecTrustSetAnchorCertificates(trust, [anchor] as CFArray) == errSecSuccess,
              SecTrustSetAnchorCertificatesOnly(trust, true) == errSecSuccess else { return false }
        return SecTrustEvaluateWithError(trust, nil)
    }

    static func isSelfSigned(_ certificate: SecCertificate) -> Bool {
        guard let subject = SecCertificateCopyNormalizedSubjectSequence(certificate) as Data?,
              let issuer = SecCertificateCopyNormalizedIssuerSequence(certificate) as Data? else { return false }
        return subject == issuer
    }

    /// The speaker CA is self-signed with the name "Invoke Local CA".
    static func isInvokeCA(_ certificate: SecCertificate) -> Bool {
        guard isSelfSigned(certificate),
              let summary = SecCertificateCopySubjectSummary(certificate) as String? else { return false }
        return summary == "Invoke Local CA"
    }

    static func certificate(fromPEM data: Data) -> SecCertificate? {
        guard let text = String(data: data, encoding: .utf8),
              let start = text.range(of: "-----BEGIN CERTIFICATE-----"),
              let end = text.range(of: "-----END CERTIFICATE-----", range: start.upperBound..<text.endIndex) else { return nil }
        let body = text[start.upperBound..<end.lowerBound].filter { !$0.isWhitespace }
        guard let der = Data(base64Encoded: String(body)) else { return nil }
        return SecCertificateCreateWithData(nil, der as CFData)
    }

    // MARK: CA download and pinning

    static func pinKey(host: String, port: Int) -> String {
        host.lowercased() + ":" + String(port == 0 ? 443 : port)
    }

    private func pinnedCA(for key: String) -> SecCertificate? {
        lock.lock(); defer { lock.unlock() }
        if let data = memory[key] { return SecCertificateCreateWithData(nil, data as CFData) }
        let pins = UserDefaults.standard.dictionary(forKey: defaultsKey) as? [String: Data] ?? [:]
        guard let data = pins[key], let cert = SecCertificateCreateWithData(nil, data as CFData) else { return nil }
        memory[key] = data
        return cert
    }

    private func store(ca: SecCertificate, for key: String) {
        let data = Self.der(ca)
        lock.lock(); defer { lock.unlock() }
        memory[key] = data
        var pins = UserDefaults.standard.dictionary(forKey: defaultsKey) as? [String: Data] ?? [:]
        pins[key] = data
        UserDefaults.standard.set(pins, forKey: defaultsKey)
    }

    private func record(_ failure: TrustFailure, host: String) {
        lock.lock(); defer { lock.unlock() }
        failures[host.lowercased()] = failure
    }

    /// Downloads http://<host>/ca.crt. Plain HTTP is fine here: the CA
    /// certificate is public, and it is only relied on if it actually signs
    /// the certificate presented on the TLS connection.
    private func fetchCA(host: String) -> SecCertificate? {
        fetchLock.lock(); defer { fetchLock.unlock() }
        guard let url = Self.caURL(host: host) else { return nil }
        let request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 6)
        let done = DispatchSemaphore(value: 0)
        var result: Data?
        var unreachable = false
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 6
        config.timeoutIntervalForResource = 8
        let plain = URLSession(configuration: config, delegate: nil, delegateQueue: OperationQueue())
        plain.dataTask(with: request) { data, response, error in
            if (response as? HTTPURLResponse)?.statusCode == 200 { result = data }
            if let error = error as? URLError,
               [.timedOut, .cannotConnectToHost, .cannotFindHost, .networkConnectionLost,
                .notConnectedToInternet, .dnsLookupFailed, .internationalRoamingOff].contains(error.code) {
                unreachable = true
            }
            done.signal()
        }.resume()
        let waited = done.wait(timeout: .now() + 8)
        plain.finishTasksAndInvalidate()
        if waited == .timedOut || unreachable {
            record(.unreachable, host: host)
            return nil
        }
        guard let result else { return nil }
        return Self.certificate(fromPEM: result)
    }

    private func fetchCAAsync(host: String) async -> SecCertificate? {
        await withCheckedContinuation { continuation in
            fetchQueue.async {
                continuation.resume(returning: self.fetchCA(host: host))
            }
        }
    }

    static func caURL(host: String) -> URL? {
        var parts = URLComponents()
        parts.scheme = "http"
        parts.host = host.contains(":") && !host.hasPrefix("[") ? "[" + host + "]" : host
        parts.path = "/ca.crt"
        return parts.url
    }
}
