import Foundation

/// JSONSerialization boxes integers as NSNumber, so `as? Double` misses
/// speaker fields such as `master_volume` and `level`.
enum JSONValue {
    static func double(_ value: Any?) -> Double? {
        switch value {
        case let number as Double: return number
        case let number as Float: return Double(number)
        case let number as Int: return Double(number)
        case let number as Int64: return Double(number)
        case let number as NSNumber: return number.doubleValue
        case let text as String: return Double(text)
        default: return nil
        }
    }

    static func int(_ value: Any?) -> Int? {
        guard let number = double(value) else { return nil }
        return Int(number.rounded())
    }

    static func bool(_ value: Any?) -> Bool? {
        switch value {
        case let flag as Bool: return flag
        case let number as NSNumber: return number.boolValue
        default: return nil
        }
    }

    static func string(_ value: Any?) -> String? {
        value as? String
    }

    static func dictionary(_ value: Any?) -> [String: Any]? {
        value as? [String: Any]
    }
}
