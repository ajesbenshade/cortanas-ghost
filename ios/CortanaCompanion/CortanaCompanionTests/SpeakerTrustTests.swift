import XCTest
import Security
@testable import CortanaCompanion

/// Public certificates read from the speakers on Dec 21, 2026 (no private keys).
final class SpeakerTrustTests: XCTestCase {
    let whiteCA = """
-----BEGIN CERTIFICATE-----
MIIBmTCCAUCgAwIBAgIUTjz1TO8HCjS9h4d/3PsefnoKFJgwCgYIKoZIzj0EAwIw
KzEYMBYGA1UEAwwPSW52b2tlIExvY2FsIENBMQ8wDQYDVQQKDAZJbnZva2UwHhcN
MjYxMTE0MTM0OTIxWhcNMzYxMTExMTM0OTIxWjArMRgwFgYDVQQDDA9JbnZva2Ug
TG9jYWwgQ0ExDzANBgNVBAoMBkludm9rZTBZMBMGByqGSM49AgEGCCqGSM49AwEH
A0IABCkoT7C7SsSrlKR7TFaMDsH8+r7pECjXjmH6ZKEyA3dg3yDMCqk+K2daJyUZ
AiqIt4pGOGlR0+3A7aa92nOjskmjQjBAMA4GA1UdDwEB/wQEAwIBBjAdBgNVHQ4E
FgQUYnuRwHGMN1/JLByK6syySTQOY30wDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjO
PQQDAgNHADBEAiBxTUAT2MziekAAp7Sh3GGbTTT6kWCnK5sswtJXBNhe4wIgQiYE
KVetezzxn9v+YweHbeXSqgCPPaqFDjujbw0THa0=
-----END CERTIFICATE-----
"""
    let whiteLeaf = """
-----BEGIN CERTIFICATE-----
MIIBuDCCAV6gAwIBAgIUDBRdmh3y6BnpnPjHH5zcfPxBECgwCgYIKoZIzj0EAwIw
KzEYMBYGA1UEAwwPSW52b2tlIExvY2FsIENBMQ8wDQYDVQQKDAZJbnZva2UwHhcN
MjYxMTE0MTM0OTIxWhcNMjkwMjE2MTM0OTIxWjAeMRwwGgYDVQQDDBNjb3J0YW5h
LXdoaXRlLmxvY2FsMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEeCm3wxZjigKc
KRQAVQQ+iWBxPdBCfOmiv2VhTQ8vj7HmpNpXd9k74Rv2dbqOZXlTh0XVv+2xYvMP
SrzfXPvd5KNtMGswOQYDVR0RBDIwMIITY29ydGFuYS13aGl0ZS5sb2NhbIINY29y
dGFuYS13aGl0ZYcECjc3AYcEwKgrATAdBgNVHQ4EFgQUTHLuzcH+Pf0KhGHwyu1w
DV/p8D8wDwYDVR0TAQH/BAUwAwEBADAKBggqhkjOPQQDAgNIADBFAiB2BLfXbsRU
WJu9tPHu2Aj+wgm07V4cwQNfhNJK3anM9AIhANK1CkzCEZ54wxvoj8RxQJGVwcwu
i5TGpQoEuyZMzcej
-----END CERTIFICATE-----
"""
    let blackCA = """
-----BEGIN CERTIFICATE-----
MIIBmjCCAUCgAwIBAgIUTWN35KreUgXi8LczF706abkAiRowCgYIKoZIzj0EAwIw
KzEYMBYGA1UEAwwPSW52b2tlIExvY2FsIENBMQ8wDQYDVQQKDAZJbnZva2UwHhcN
MjYxMTEyMjIwNjQzWhcNMzYxMTA5MjIwNjQzWjArMRgwFgYDVQQDDA9JbnZva2Ug
TG9jYWwgQ0ExDzANBgNVBAoMBkludm9rZTBZMBMGByqGSM49AgEGCCqGSM49AwEH
A0IABLriRff+4HTIhBkr8axAMWIgDnijeSIIAryw3d038SHASkO0zzQWv18toF/1
5qQF2X3Hiudr5Mr8b03vtgLvB4CjQjBAMA4GA1UdDwEB/wQEAwIBBjAdBgNVHQ4E
FgQUDCMvTeHVEs/i8JJ33gmc3ObbdgAwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjO
PQQDAgNIADBFAiEA2iql8tiXQPw9PsDgdkNmMN5a8630Dn55dqpuTT16Pw0CIAc3
yq2RdN+rPVecUp2c5OANEaXSzWyiPnkyk4adB5sF
-----END CERTIFICATE-----
"""
    let blackLeaf = """
-----BEGIN CERTIFICATE-----
MIIBtzCCAV6gAwIBAgIUcpcknJpfU60UR3khrpwuZxsxsDowCgYIKoZIzj0EAwIw
KzEYMBYGA1UEAwwPSW52b2tlIExvY2FsIENBMQ8wDQYDVQQKDAZJbnZva2UwHhcN
MjYxMTE1MDA0NjE0WhcNMjkwMjE3MDA0NjE0WjAeMRwwGgYDVQQDDBNjb3J0YW5h
LWJsYWNrLmxvY2FsMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEqJsnn7/ieqJp
h1/z+QvECKZt1WtQyPjea67WwXoanz9qlhh0Qb7uPcGHboTkEBJBw9+Gunchctc0
cnzvGOX5NqNtMGswOQYDVR0RBDIwMIITY29ydGFuYS1ibGFjay5sb2NhbIINY29y
dGFuYS1ibGFja4cECjc3AYcEwKgrATAdBgNVHQ4EFgQUkFNjluQQewoZ8ZqWMp0l
hf/ppBgwDwYDVR0TAQH/BAUwAwEBADAKBggqhkjOPQQDAgNHADBEAiBZCKXclauN
yE9JILpVrQB2A/90kc+fS1ZN24+GzvfG6gIgQgxNkgmOiCezgOkgNZw5WIqADMrd
1+laiMbHj24Iw9g=
-----END CERTIFICATE-----
"""

    func cert(_ pem: String) throws -> SecCertificate {
        try XCTUnwrap(SpeakerTrust.certificate(fromPEM: Data(pem.utf8)))
    }

    func testSpeakerHostsAreScoped() {
        for host in ["192.168.1.84", "192.168.1.19", "10.77.0.3", "10.77.0.2", "172.16.0.9", "172.31.255.1",
                     "169.254.10.1", "192.168.43.1", "10.55.55.1", "127.0.0.1", "cortana-white.local",
                     "fd00::1", "[fd00::1]", "fe80::1%en0"] {
            XCTAssertTrue(SpeakerTrust.isSpeakerHost(host), host)
        }
        for host in ["example.com", "cortana.esbenshade.online", "8.8.8.8", "1.1.1.1", "172.15.0.1",
                     "172.32.0.1", "100.63.0.1", "2001:db8::1", "localhost", "", "192.168.1.84.example.com"] {
            XCTAssertFalse(SpeakerTrust.isSpeakerHost(host), host)
        }
        XCTAssertFalse(SpeakerTrust.isSpeakerHost(nil))
    }

    func testLeafVerifiesAgainstItsOwnInvokeCA() throws {
        let wca = try cert(whiteCA), wleaf = try cert(whiteLeaf)
        let bca = try cert(blackCA), bleaf = try cert(blackLeaf)
        XCTAssertTrue(SpeakerTrust.isInvokeCA(wca))
        XCTAssertTrue(SpeakerTrust.isInvokeCA(bca))
        XCTAssertFalse(SpeakerTrust.isInvokeCA(wleaf))
        XCTAssertFalse(SpeakerTrust.isSelfSigned(wleaf))
        XCTAssertTrue(SpeakerTrust.verify(chain: [wleaf], anchor: wca))
        XCTAssertTrue(SpeakerTrust.verify(chain: [bleaf], anchor: bca))
    }

    func testLeafFromOtherSpeakerIsRejected() throws {
        let wca = try cert(whiteCA), bca = try cert(blackCA)
        let wleaf = try cert(whiteLeaf), bleaf = try cert(blackLeaf)
        XCTAssertFalse(SpeakerTrust.verify(chain: [bleaf], anchor: wca))
        XCTAssertFalse(SpeakerTrust.verify(chain: [wleaf], anchor: bca))
        // A leaf offered as the "CA" download is not an Invoke Local CA, so it is never pinned.
        XCTAssertFalse(SpeakerTrust.isInvokeCA(wleaf))
    }

    func testPEMParsingRejectsGarbage() {
        XCTAssertNil(SpeakerTrust.certificate(fromPEM: Data("<!DOCTYPE html>".utf8)))
        XCTAssertNil(SpeakerTrust.certificate(fromPEM: Data("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----".utf8)))
    }

    func testPinKeyNormalizesHost() {
        XCTAssertEqual(SpeakerTrust.pinKey(host: "Cortana-White.local", port: 0), "cortana-white.local:443")
        XCTAssertEqual(SpeakerTrust.pinKey(host: "192.168.1.84", port: 443), "192.168.1.84:443")
    }

    func testCAURLBuildsHTTPDownload() {
        XCTAssertEqual(SpeakerTrust.caURL(host: "192.168.1.84")?.absoluteString, "http://192.168.1.84/ca.crt")
        XCTAssertEqual(SpeakerTrust.caURL(host: "fd00::1")?.absoluteString, "http://[fd00::1]/ca.crt")
    }

    func testResetPinClearsStoredCertificate() throws {
        let host = "192.168.1.84"
        SpeakerTrust.shared.resetPin(for: host)
        XCTAssertNil(SpeakerTrust.shared.lastFailure(for: host))
    }
}
