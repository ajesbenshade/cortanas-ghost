import SwiftUI
import WebKit

struct Dashboard: View, Identifiable {
    let url: URL
    var id: URL { url }
    @State private var failed = false

    var body: some View {
        TrustedDashboard(url: url, failed: $failed)
            .ignoresSafeArea()
            .overlay(alignment: .bottom) {
                if failed {
                    Text("Could not load the speaker dashboard. Native Speaker Controls still work over the pinned certificate.")
                        .font(.footnote).padding().panel().padding()
                }
            }
    }
}

struct TrustedDashboard: UIViewRepresentable {
    let url: URL
    @Binding var failed: Bool

    func makeCoordinator() -> Coordinator { Coordinator(failed: $failed) }

    func makeUIView(context: Context) -> WKWebView {
        let view = WKWebView()
        view.navigationDelegate = context.coordinator
        view.backgroundColor = .black
        Task {
            if let host = SpeakerAddress.host(of: url) {
                await SpeakerTrust.shared.prepare(host: host)
            }
            await MainActor.run { view.load(URLRequest(url: url, timeoutInterval: 12)) }
        }
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {}

    final class Coordinator: NSObject, WKNavigationDelegate {
        var failed: Binding<Bool>
        init(failed: Binding<Bool>) { self.failed = failed }

        func webView(_ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge,
                     completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
            SpeakerTrust.shared.evaluate(challenge, completionHandler: completionHandler)
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            failed.wrappedValue = true
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            failed.wrappedValue = true
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            failed.wrappedValue = false
        }
    }
}

struct AddressSheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var saved = SavedSpeakers.shared
    @State private var address = ""
    @State private var nickname = ""
    @State private var dashboard: Dashboard?

    private var url: URL? { SpeakerAddress.parse(address) }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 20) {
                Text("On the same Wi-Fi or home VPN, enter your speaker’s IP address or local hostname.")
                    .foregroundStyle(.secondary)
                TextField("Speaker address", text: $address).keyboardType(.URL)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().panel()
                TextField("Nickname (optional)", text: $nickname)
                    .textInputAutocapitalization(.words).panel()
                if let url {
                    NavigationLink {
                        SpeakerControls(url: url)
                    } label: {
                        Label("Open Controls", systemImage: "waveform").frame(maxWidth: .infinity)
                    }.primaryAction()
                    .simultaneousGesture(TapGesture().onEnded { persist(url) })
                }
                Button("Open Web Dashboard") {
                    if let url {
                        persist(url)
                        dashboard = Dashboard(url: url)
                    }
                }.disabled(url == nil)
                Text("The web dashboard opens in the app and trusts this speaker’s local certificate.")
                    .font(.footnote).foregroundStyle(.secondary)
                Spacer()
            }.padding().background(Color.ink).navigationTitle("Open by address")
                .toolbar { Button("Done") { dismiss() } }
                .fullScreenCover(item: $dashboard) { $0 }
        }
    }

    private func persist(_ url: URL) {
        guard let host = SpeakerAddress.host(of: url) else { return }
        let name = nickname.trimmingCharacters(in: .whitespacesAndNewlines)
        saved.upsert(host: host, name: name.isEmpty ? host : name, nickname: name.isEmpty ? nil : name)
        SpeakerShare.remember(url: url, name: name.isEmpty ? host : name)
    }
}
