import Foundation

enum ProvisionMode: String, Codable, CaseIterable {
    case fallback, primary
}

enum GateReason: String, Codable {
    case wifiDisconnected = "wifi_disconnected", setupAP = "setup_ap"
    case buttonWindow = "button_window", dashboardWindow = "dashboard_window", locked
}

struct SpeakerStatus: Codable {
    let v: Int
    let deviceName: String
    let wifiConnected: Bool
    let wifiSSID: String?
    let ip: String?
    let vpnEnabled: Bool
    let vpnAddress: String?
    let vpnConnected: Bool
    let provisioningAllowed: Bool
    let gateReason: GateReason

    enum CodingKeys: String, CodingKey {
        case v, ip
        case deviceName = "device_name", wifiConnected = "wifi_connected", wifiSSID = "wifi_ssid"
        case vpnEnabled = "vpn_enabled", vpnAddress = "vpn_address", vpnConnected = "vpn_connected"
        case provisioningAllowed = "provisioning_allowed", gateReason = "gate_reason"
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(v, forKey: .v)
        try container.encode(deviceName, forKey: .deviceName)
        try container.encode(wifiConnected, forKey: .wifiConnected)
        try container.encode(wifiSSID, forKey: .wifiSSID)
        try container.encode(ip, forKey: .ip)
        try container.encode(vpnEnabled, forKey: .vpnEnabled)
        try container.encode(vpnAddress, forKey: .vpnAddress)
        try container.encode(vpnConnected, forKey: .vpnConnected)
        try container.encode(provisioningAllowed, forKey: .provisioningAllowed)
        try container.encode(gateReason, forKey: .gateReason)
    }
}

struct ScanRequest: Codable {
    let scan: Bool
}

struct WiFiNetwork: Codable, Identifiable {
    enum Security: String, Codable { case open, wpa2, wpa3, wep, other }
    let ssid: String
    let rssi: Int
    let security: Security
    let saved: ProvisionMode?
    var id: String { ssid }

    enum CodingKeys: String, CodingKey { case ssid, rssi, security, saved }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(ssid, forKey: .ssid)
        try container.encode(rssi, forKey: .rssi)
        try container.encode(security, forKey: .security)
        try container.encode(saved, forKey: .saved)
    }
}

struct ScanResult: Codable {
    let v: Int
    let scanning: Bool
    let networks: [WiFiNetwork]
}

struct ProvisionRequest: Codable {
    let v: Int
    let ssid: String
    let password: String
    let mode: ProvisionMode
    let connectNow: Bool

    enum CodingKeys: String, CodingKey {
        case v, ssid, password, mode
        case connectNow = "connect_now"
    }

    init(ssid: String, password: String, mode: ProvisionMode = .fallback, connectNow: Bool = true) {
        v = 1
        self.ssid = ssid
        self.password = password
        self.mode = mode
        self.connectNow = connectNow
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        v = try container.decode(Int.self, forKey: .v)
        ssid = try container.decode(String.self, forKey: .ssid)
        password = try container.decodeIfPresent(String.self, forKey: .password) ?? ""
        mode = try container.decodeIfPresent(ProvisionMode.self, forKey: .mode) ?? .fallback
        connectNow = try container.decodeIfPresent(Bool.self, forKey: .connectNow) ?? true
    }
}

enum ProvisionError: String, Codable, CaseIterable {
    case locked, badRequest = "bad_request", wrongPassword = "wrong_password"
    case notFound = "not_found", timeout, busy, saveFailed = "save_failed"

    var message: String {
        switch self {
        case .locked: return "Provisioning is locked on the speaker"
        case .badRequest: return "The speaker rejected the request"
        case .wrongPassword: return "Wrong password"
        case .notFound: return "Network not found"
        case .timeout: return "Connection timed out"
        case .busy: return "The speaker is busy"
        case .saveFailed: return "Could not save the network"
        }
    }
}

struct ProvisionResult: Codable {
    enum State: String, Codable { case idle, connecting, connected, saved, failed }
    let v: Int
    let status: State
    let ssid: String?
    let ip: String?
    let mode: ProvisionMode?
    let vpnConnected: Bool?
    let error: ProvisionError?

    enum CodingKeys: String, CodingKey {
        case v, status, ssid, ip, mode, error
        case vpnConnected = "vpn_connected"
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(v, forKey: .v)
        try container.encode(status, forKey: .status)
        try container.encodeIfPresent(ssid, forKey: .ssid)
        if status == .connecting { try container.encode(ip, forKey: .ip) }
        else { try container.encodeIfPresent(ip, forKey: .ip) }
        try container.encodeIfPresent(mode, forKey: .mode)
        try container.encodeIfPresent(vpnConnected, forKey: .vpnConnected)
        try container.encodeIfPresent(error, forKey: .error)
    }
}
