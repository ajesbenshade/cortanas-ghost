import CoreBluetooth

enum CortanaBLEUUIDs {
    static let service = CBUUID(string: "C047A4A0-0001-4C7A-9B1E-5E6D7C8F9A01")
    static let status = CBUUID(string: "C047A4A0-0002-4C7A-9B1E-5E6D7C8F9A01")
    static let scan = CBUUID(string: "C047A4A0-0003-4C7A-9B1E-5E6D7C8F9A01")
    static let provision = CBUUID(string: "C047A4A0-0004-4C7A-9B1E-5E6D7C8F9A01")
    static let result = CBUUID(string: "C047A4A0-0005-4C7A-9B1E-5E6D7C8F9A01")
    static let all = [status, scan, provision, result]
}
