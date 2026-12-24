import XCTest
@testable import CortanaCompanion

final class ProtocolTests: XCTestCase {
    func testFramesAtDifferentMTUs() throws {
        for size in [20, 100, 244] {
            for length in [0, 5, 200] {
                let message = Data((0..<length).map { UInt8($0 % 256) })
                let frames = try FrameCodec.encode(message, id: 255, maxFrameSize: size)
                XCTAssertTrue(frames.allSatisfy { $0.count <= size })
                var assembler = FrameAssembler()
                var result: Data?
                for frame in frames { result = assembler.receive(frame) ?? result }
                XCTAssertEqual(result, message)
            }
        }
    }

    func testInvalidFramesAndExpiry() throws {
        var assembler = FrameAssembler()
        let frames = try FrameCodec.encode(Data(repeating: 1, count: 40), id: 1, maxFrameSize: 20)
        XCTAssertNil(assembler.receive(Data([0, 1, 0])))
        XCTAssertNil(assembler.receive(frames[0]))
        XCTAssertNil(assembler.receive(frames[2]))
        XCTAssertNil(assembler.receive(frames[1]))
        XCTAssertNil(assembler.receive(frames[0], now: Date(timeIntervalSince1970: 0)))
        XCTAssertNil(assembler.receive(frames[1], now: Date(timeIntervalSince1970: 10)))
        XCTAssertNil(assembler.receive(frames[0]))
        let replacement = try FrameCodec.encode(Data("replacement".utf8), id: 2, maxFrameSize: 20)
        XCTAssertEqual(assembler.receive(replacement[0]), Data("replacement".utf8))
        XCTAssertThrowsError(try FrameCodec.encode(Data(repeating: 0, count: 2177), id: 0, maxFrameSize: 20))
        XCTAssertThrowsError(try FrameCodec.encode(Data(repeating: 0, count: 4097), id: 0, maxFrameSize: 100))
        let oversized = try FrameCodec.encode(Data(repeating: 0, count: 4096), id: 2, maxFrameSize: 100)
        for frame in oversized.dropLast() { XCTAssertNil(assembler.receive(frame)) }
        var last = oversized.last!
        last.append(0)
        XCTAssertNil(assembler.receive(last))
    }

    func testJSONPayloads() throws {
        try roundTrip(ScanRequest.self, #"{"scan":true}"#)
        try roundTrip(SpeakerStatus.self, #"{"v":1,"device_name":"Cortana Black","wifi_connected":true,"wifi_ssid":"iPhone","ip":"172.20.10.3","vpn_enabled":true,"vpn_address":"10.77.0.2/32","vpn_connected":true,"provisioning_allowed":false,"gate_reason":"locked"}"#)
        try roundTrip(SpeakerStatus.self, #"{"v":1,"device_name":"Cortana","wifi_connected":false,"wifi_ssid":null,"ip":null,"vpn_enabled":false,"vpn_address":null,"vpn_connected":false,"provisioning_allowed":true,"gate_reason":"wifi_disconnected"}"#)
        try roundTrip(ScanResult.self, #"{"v":1,"scanning":false,"networks":[{"ssid":"HomeNet","rssi":-48,"security":"wpa2","saved":"primary"},{"ssid":"iPhone","rssi":-61,"security":"wpa2","saved":"fallback"},{"ssid":"Cafe","rssi":-80,"security":"open","saved":null}]}"#)
        try roundTrip(ProvisionRequest.self, #"{"v":1,"ssid":"iPhone","password":"example","mode":"fallback","connect_now":true}"#)
        let request = try JSONDecoder().decode(ProvisionRequest.self, from: Data(#"{"v":1,"ssid":"Cafe"}"#.utf8))
        XCTAssertEqual(request.mode, .fallback)
        XCTAssertTrue(request.connectNow)
        XCTAssertEqual(request.password, "")
        for error in ProvisionError.allCases {
            let json = #"{"v":1,"status":"failed","ssid":"iPhone","error":"\#(error.rawValue)"}"#
            try roundTrip(ProvisionResult.self, json)
        }
        for json in [
            #"{"v":1,"status":"idle"}"#,
            #"{"v":1,"status":"connecting","ssid":"iPhone","ip":null}"#,
            #"{"v":1,"status":"connected","ssid":"iPhone","ip":"172.20.10.3","mode":"fallback","vpn_connected":false}"#,
            #"{"v":1,"status":"saved","ssid":"iPhone","ip":"172.20.10.3","mode":"fallback","vpn_connected":false}"#
        ] { try roundTrip(ProvisionResult.self, json) }
    }

    private func roundTrip<T: Codable>(_ type: T.Type, _ json: String) throws {
        let input = Data(json.utf8)
        let decoded = try JSONDecoder().decode(type, from: input)
        let encoded = try JSONEncoder().encode(decoded)
        let expected = try JSONSerialization.jsonObject(with: input) as! NSDictionary
        let actual = try JSONSerialization.jsonObject(with: encoded) as! NSDictionary
        XCTAssertEqual(actual, expected)
    }
}
