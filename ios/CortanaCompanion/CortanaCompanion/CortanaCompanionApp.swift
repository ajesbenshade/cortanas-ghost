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
    @StateObject private var central = SpeakerCentral()
    var body: some View {
        NavigationStack { NearbySpeakersView() }
            .environmentObject(central).tint(.ice)
    }
}
