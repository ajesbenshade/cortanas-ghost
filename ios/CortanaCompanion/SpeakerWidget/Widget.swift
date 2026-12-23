import WidgetKit
import SwiftUI

struct Entry: TimelineEntry {
    let date = Date()
    let name: String
}

struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry { Entry(name: "Cortana") }
    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
        completion(Entry(name: speakerName()))
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        completion(Timeline(entries: [Entry(name: speakerName())], policy: .never))
    }

    private func speakerName() -> String {
        let suite = UserDefaults(suiteName: "group.com.cortanasghost.companion")
        let name = suite?.string(forKey: "lastSpeakerName") ?? UserDefaults.standard.string(forKey: "lastSpeakerName") ?? ""
        return name.isEmpty ? "Cortana" : name
    }
}

@main
struct SpeakerWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "SpeakerControls", provider: Provider()) { entry in
            if #available(iOSApplicationExtension 17.0, *) {
                SpeakerIcon(name: entry.name).containerBackground(.clear, for: .widget)
            } else { SpeakerIcon(name: entry.name) }
        }
        .configurationDisplayName("Speaker controls")
        .description("Open Cortana to control your last paired speaker.")
        .supportedFamilies([.accessoryCircular, .accessoryRectangular])
    }
}

struct SpeakerIcon: View {
    @Environment(\.widgetFamily) var family
    let name: String
    var body: some View {
        HStack {
            Image(systemName: "hifispeaker.fill").font(.title2)
            if family == .accessoryRectangular {
                VStack(alignment: .leading) {
                    Text(name).font(.headline)
                    Text("Controls").font(.caption)
                }
            }
        }.widgetURL(URL(string: "cortanacompanion://controls")).accessibilityLabel("Open \(name) controls")
    }
}
