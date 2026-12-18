import SwiftUI

@main
struct CortanaCompanionApp: App {
    @StateObject private var central = SpeakerCentral()

    var body: some Scene {
        WindowGroup {
            NavigationStack {
                NearbySpeakersView()
            }
            .environmentObject(central)
        }
    }
}
