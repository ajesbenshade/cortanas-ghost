import AppIntents

struct OpenSpeaker: AppIntent {
    static var title: LocalizedStringResource = "Open speaker controls"
    static var openAppWhenRun = true
    @MainActor func perform() async throws -> some IntentResult {
        UserDefaults.standard.set(true, forKey: "openSpeaker")
        return .result()
    }
}

struct SpeakerShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: OpenSpeaker(), phrases: ["Open \(.applicationName) speaker controls"],
                    shortTitle: "Speaker controls", systemImageName: "hifispeaker.fill")
    }
}
