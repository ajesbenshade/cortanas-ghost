import SwiftUI
import SafariServices

struct Dashboard: UIViewControllerRepresentable, Identifiable {
    let url: URL
    var id: URL { url }
    func makeUIViewController(context: Context) -> SFSafariViewController {
        let browser = SFSafariViewController(url: url)
        browser.preferredControlTintColor = UIColor(Color.ice)
        return browser
    }
    func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}

struct AddressSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var address = ""
    @State private var dashboard: Dashboard?

    private var url: URL? {
        let host = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty, host.allSatisfy({ $0.isLetter || $0.isNumber || ".-".contains($0) }),
              let url = URL(string: "https://" + host), url.host != nil else { return nil }
        return url
    }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 20) {
                Text("On the same Wi-Fi or home VPN, enter your speaker’s IP address or local hostname.")
                    .foregroundStyle(.secondary)
                if let url { NavigationLink("Controls and room tuning") { SpeakerControls(url: url) } }
                TextField("Speaker address", text: $address).keyboardType(.URL)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().panel()
                Button("Open Dashboard") {
                    if let url { dashboard = Dashboard(url: url) }
                }.primaryAction().disabled(url == nil)
                Spacer()
            }.padding().background(Color.ink).navigationTitle("Open by address")
                .toolbar { Button("Done") { dismiss() } }
                .fullScreenCover(item: $dashboard) { $0.ignoresSafeArea() }
        }
    }
}
