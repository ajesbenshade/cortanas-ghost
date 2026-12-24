import SwiftUI

@main
struct CortanaCompanionApp: App {
    var body: some Scene {
        WindowGroup {
            #if DEBUG && targetEnvironment(simulator)
            if let scene = CompanionPreview.Scene(rawValue: ProcessInfo.processInfo.environment["COMPANION_PREVIEW"] ?? "") {
                CompanionPreview(scene)
            } else { CompanionRoot() }
            #else
            CompanionRoot()
            #endif
        }
    }
}

private struct CompanionRoot: View {
    @AppStorage("openSpeaker") private var openSpeaker = false
    @AppStorage("lastSpeaker") private var lastSpeaker = ""
    @StateObject private var saved = SavedSpeakers.shared
    @StateObject private var central = SpeakerCentral()
    var body: some View {
        NavigationStack { NearbySpeakersView() }
            .environmentObject(central).tint(.ice)
            .onOpenURL { url in
                if url.scheme == "cortanacompanion" && url.host == "controls" { openSpeaker = true }
            }
            .sheet(isPresented: $openSpeaker) {
                if let url = URL(string: SpeakerShare.lastSpeakerURL.isEmpty ? lastSpeaker : SpeakerShare.lastSpeakerURL), url.scheme == "https" {
                    NavigationStack { SpeakerControls(url: url) }.tint(.ice)
                } else { AddressSheet() }
            }
            .environmentObject(saved)
    }
}
