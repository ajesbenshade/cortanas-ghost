import Foundation
import Security

@MainActor
final class KeychainStore: ObservableObject {
    @Published private(set) var presets: [TravelPreset] = []
    @Published var problem: String?
    private let query: [String: Any]

    init(service: String = "com.cortanasghost.companion.travel") {
        query = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: "networks"
        ]
        reload()
    }

    @discardableResult
    func reload() -> Bool {
        problem = nil
        var request = query
        request[kSecReturnData as String] = true
        var item: CFTypeRef?
        let result = SecItemCopyMatching(request as CFDictionary, &item)
        if result == errSecItemNotFound { presets = []; return true }
        guard result == errSecSuccess, let data = item as? Data,
              let values = try? JSONDecoder().decode([TravelPreset].self, from: data) else {
            problem = "Couldn’t read travel presets. Unlock your iPhone and try again."
            return false
        }
        presets = values
        return true
    }

    @discardableResult
    func store(_ preset: TravelPreset, remove: Bool = false) -> Bool {
        guard reload() else { return false }
        var values = presets.filter { $0.id != preset.id }
        if !remove { values.insert(preset, at: 0) }
        if values.isEmpty {
            let result = SecItemDelete(query as CFDictionary)
            guard result == errSecSuccess || result == errSecItemNotFound else {
                problem = "Couldn’t remove this preset from Keychain."
                return false
            }
            presets = []
            return true
        }
        guard let data = try? JSONEncoder().encode(values) else { return false }
        let attributes: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        ]
        var result = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if result == errSecItemNotFound {
            result = SecItemAdd(query.merging(attributes) { _, new in new } as CFDictionary, nil)
        }
        guard result == errSecSuccess else {
            problem = "Keychain couldn’t update your presets. Try again."
            return false
        }
        presets = values
        return true
    }
}
