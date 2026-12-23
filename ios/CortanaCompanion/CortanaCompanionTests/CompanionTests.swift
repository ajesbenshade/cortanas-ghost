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
        XCTAssertTrue(speaker.calibrating)
        XCTAssertGreaterThan(speaker.calibrationProgress, 0.2)
        XCTAssertFalse(speaker.paired)
    }

    @MainActor
    func testIntegerJSONVolumeAndMute() throws {
        let speaker = LiveSpeaker(try XCTUnwrap(URL(string: "https://192.168.1.84")))
        speaker.receive(["type": "ConfigLoaded", "data": ["master_volume": 42, "device_name": "Cortana White", "group_enabled": false]])
        XCTAssertEqual(speaker.volume, 42)
        speaker.receive(["type": "VolumeChanged", "data": ["source": "System", "level": 17]])
        XCTAssertEqual(speaker.volume, 17)
        speaker.receive(["type": "DspInfo", "data": ["mic_muted": true, "dsp_volume": 10, "version": "1", "hybridflow": 1]])
        XCTAssertTrue(speaker.muted)
        speaker.receive(["type": "GroupStatus", "data": ["enabled": false, "role": "standalone", "group_name": "", "peers": [], "channel": "stereo"]])
        XCTAssertFalse(speaker.grouped)
        XCTAssertEqual(speaker.groupRole, "standalone")
    }

    @MainActor
    func testMusicAndSpotifyDecoding() throws {
        let speaker = LiveSpeaker(try XCTUnwrap(URL(string: "https://192.168.1.19")))
        speaker.receive(["type": "MusicStatus", "data": ["title": "Dreams", "artist": "Fleetwood Mac", "playing": true, "cover_url": "https://example.invalid/cover.jpg"]])
        XCTAssertEqual(speaker.title, "Dreams")
        XCTAssertEqual(speaker.source, "Music")
        XCTAssertTrue(speaker.playing)
        speaker.receive(["type": "SpotifyStatus", "data": ["is_playing": false, "track": ["title": "Song", "artist": "Artist"]]])
        XCTAssertEqual(speaker.title, "Song")
        XCTAssertEqual(speaker.source, "Spotify")
        XCTAssertFalse(speaker.playing)
    }

    func testDashboardAddresses() {
        XCTAssertEqual(status("192.168.1.5", vpn: "10.1.2.3/32").dashboardURL?.absoluteString, "https://192.168.1.5")
        XCTAssertEqual(status(nil, vpn: "10.1.2.3/32").dashboardURL?.absoluteString, "https://10.1.2.3")
        XCTAssertEqual(status("fd00::1/64").dashboardURL?.absoluteString, "https://[fd00::1]")
        XCTAssertNil(status("192.168.1.1@elsewhere.example").dashboardURL)
        XCTAssertNil(status("10.0.0.1", online: false).dashboardURL)
    }

    func testSpeakerAddressParsing() {
        XCTAssertEqual(SpeakerAddress.parse("192.168.1.84")?.absoluteString, "https://192.168.1.84")
        XCTAssertEqual(SpeakerAddress.parse("192.168.1.19")?.absoluteString, "https://192.168.1.19")
        XCTAssertEqual(SpeakerAddress.parse("cortana-white.local")?.absoluteString, "https://cortana-white.local")
        XCTAssertEqual(SpeakerAddress.parse("https://10.77.0.2")?.host, "10.77.0.2")
        XCTAssertEqual(SpeakerAddress.parse("fd00::1")?.absoluteString, "https://[fd00::1]")
        XCTAssertNil(SpeakerAddress.parse("http://192.168.1.84"))
        XCTAssertNil(SpeakerAddress.parse("192.168.1.1@elsewhere.example"))
    }

    func testBridgeAddressParsing() {
        XCTAssertEqual(BridgeAddress.parse("192.168.1.120:8765")?.absoluteString, "http://192.168.1.120:8765/v1/schedule")
        XCTAssertEqual(BridgeAddress.parse("192.168.1.120")?.absoluteString, "http://192.168.1.120:8765/v1/schedule")
        XCTAssertEqual(BridgeAddress.parse("https://cortana.esbenshade.online")?.scheme, "https")
        XCTAssertNil(BridgeAddress.parse("http://example.com"))
    }

    func testVPNLabels() {
        XCTAssertEqual(status(nil, online: false).vpnLabel, "Off")
        XCTAssertEqual(status("10.0.0.1").vpnLabel, "Connecting")
        XCTAssertEqual(status(nil, vpn: "10.0.0.2").vpnLabel, "WireGuard Up")
    }

    @MainActor
    func testSavedSpeakersRoundTrip() {
        let suite = "companion.tests." + UUID().uuidString
        let store = UserDefaults(suiteName: suite)!
        store.removePersistentDomain(forName: suite)
        let first = SavedSpeakers(store: store)
        first.upsert(host: "192.168.1.84", name: "Cortana White")
        first.upsert(host: "192.168.1.19", name: "Cortana Black")
        let second = SavedSpeakers(store: store)
        XCTAssertEqual(second.speakers.map(\.host), ["192.168.1.19", "192.168.1.84"])
        second.remove(second.speakers[0])
        XCTAssertEqual(SavedSpeakers(store: store).speakers.map(\.name), ["Cortana White"])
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
