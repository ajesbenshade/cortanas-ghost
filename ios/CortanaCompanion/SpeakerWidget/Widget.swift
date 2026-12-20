import WidgetKit
import SwiftUI

struct Entry: TimelineEntry { let date = Date() }
struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry { Entry() }
    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) { completion(Entry()) }
    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        completion(Timeline(entries: [Entry()], policy: .never))
    }
}

@main
struct SpeakerWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "SpeakerControls", provider: Provider()) { _ in
            if #available(iOSApplicationExtension 17.0, *) {
                SpeakerIcon().containerBackground(.clear, for: .widget)
            } else { SpeakerIcon() }
        }
        .configurationDisplayName("Speaker controls")
        .description("Open Cortana to control your last paired speaker.")
        .supportedFamilies([.accessoryCircular, .accessoryRectangular])
    }
}

struct SpeakerIcon: View {
    @Environment(\.widgetFamily) var family
    var body: some View {
        HStack {
            Image(systemName: "hifispeaker.fill").font(.title2)
            if family == .accessoryRectangular {
                VStack(alignment: .leading) {
                    Text("Cortana").font(.headline)
                    Text("Speaker controls").font(.caption)
                }
            }
        }.widgetURL(URL(string: "cortanacompanion://controls")).accessibilityLabel("Open Cortana speaker controls")
    }
}
