import XCTest
@testable import CortanaCompanion

final class CompanionTests: XCTestCase {
    private func status(_ address: String?, vpn: String? = nil, online: Bool = true) -> SpeakerStatus {
        SpeakerStatus(v: 1, deviceName: "Invoke", wifiConnected: online, wifiSSID: nil, ip: address,
                      vpnEnabled: true, vpnAddress: vpn, vpnConnected: vpn != nil,
                      provisioningAllowed: false, gateReason: .locked)
    }

    @MainActor
    func testRoomTuningUpdates() throws {
        let speaker = LiveSpeaker(try XCTUnwrap(URL(string: "https://192.168.1.5")))
        let packet = #"{"type":"RoomStatus","data":"Tone 4 of 18 · 160 Hz","gains":[0,0,0,-32,0,0,0,0,0]}"#
        speaker.receive(try XCTUnwrap(JSONSerialization.jsonObject(with: Data(packet.utf8)) as? [String: Any]))
        XCTAssertEqual(speaker.room, "Tone 4 of 18 · 160 Hz")
        XCTAssertEqual(speaker.gains, [0,0,0,-32,0,0,0,0,0])
        XCTAssertFalse(speaker.paired)
    }

    func testDashboardAddresses() {
        XCTAssertEqual(status("192.168.1.5", vpn: "10.1.2.3/32").dashboardURL?.absoluteString, "https://192.168.1.5")
        XCTAssertEqual(status(nil, vpn: "10.1.2.3/32").dashboardURL?.absoluteString, "https://10.1.2.3")
        XCTAssertEqual(status("fd00::1/64").dashboardURL?.absoluteString, "https://[fd00::1]")
        XCTAssertNil(status("192.168.1.1@elsewhere.example").dashboardURL)
        XCTAssertNil(status("10.0.0.1", online: false).dashboardURL)
    }

    func testVPNLabels() {
        XCTAssertEqual(status(nil, online: false).vpnLabel, "Off")
        XCTAssertEqual(status("10.0.0.1").vpnLabel, "Connecting")
        XCTAssertEqual(status(nil, vpn: "10.0.0.2").vpnLabel, "WireGuard Up")
    }

    @MainActor
    func testPresetRoundTripAndRemoval() {
        let service = "companion.tests." + UUID().uuidString
        let first = KeychainStore(service: service)
        let preset = TravelPreset(ssid: "Test hotspot", password: "example")
        XCTAssertTrue(first.store(preset))
        let second = KeychainStore(service: service)
        XCTAssertEqual(second.presets, [preset])
        let replacement = TravelPreset(ssid: preset.ssid, password: "replacement")
        XCTAssertTrue(second.store(replacement))
        XCTAssertTrue(first.reload())
        XCTAssertEqual(first.presets, [replacement])
        XCTAssertTrue(first.store(replacement, remove: true))
        XCTAssertTrue(second.reload())
        XCTAssertTrue(second.presets.isEmpty)
    }
}
