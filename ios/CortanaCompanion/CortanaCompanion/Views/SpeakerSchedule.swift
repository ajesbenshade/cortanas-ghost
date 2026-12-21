import SwiftUI

private struct ScheduledItem: Decodable, Identifiable {
    let id: String
    let kind: String
    let next: TimeInterval
    let label: String?
    let text: String?
}

struct SpeakerSchedule: View {
    @State private var host = ""
    @State private var token = ""
    @State private var items: [ScheduledItem] = []
    @State private var kind = "timer"
    @State private var label = ""
    @State private var minutes = 5
    @State private var time = Date().addingTimeInterval(3600)
    @State private var days = "once"
    @State private var music = ""
    @State private var busy = false
    @State private var status = ""
    @State private var connected = false
    @State private var removing: ScheduledItem?

    var body: some View {
        Form {
            Section("Voice bridge") {
                TextField("Bridge host and port", text: $host)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    .onChange(of: host) { _ in token = ""; connected = false; items = [] }
                SecureField("Bridge token", text: $token)
                    .onChange(of: token) { _ in connected = false; items = [] }
                Button(connected ? "Refresh" : "Connect over HTTPS") { request() }
                    .disabled(host.isEmpty || token.isEmpty)
                if busy { ProgressView() }
                if !status.isEmpty { Text(status).font(.footnote) }
            }
            if connected {
                Section("Coming up") {
                    if items.isEmpty { Text("Nothing scheduled").foregroundStyle(.secondary) }
                    ForEach(items) { item in
                        HStack {
                            VStack(alignment: .leading) {
                                Text([item.kind.capitalized, item.text ?? item.label ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                                Text(Date(timeIntervalSince1970: item.next), format: .dateTime.month().day().hour().minute()).font(.caption)
                            }
                            Spacer()
                            Button(role: .destructive) { removing = item } label: {
                                Image(systemName: "trash").accessibilityLabel("Cancel scheduled item")
                            }
                        }
                    }
                }
                Section("Add to schedule") {
                    Picker("Type", selection: $kind) {
                        ForEach(["timer","alarm","reminder"], id: \.self) { Text($0.capitalized) }
                    }.pickerStyle(.segmented)
                    TextField(kind == "reminder" ? "Remind me to…" : "Name", text: $label)
                    if kind == "timer" {
                        Stepper("\(minutes) minutes", value: $minutes, in: 1...1440)
                    } else {
                        DatePicker("Bridge local time", selection: $time, displayedComponents: kind == "alarm" ? [.hourAndMinute] : [.date,.hourAndMinute])
                    }
                    if kind == "alarm" {
                        Picker("Repeat", selection: $days) {
                            ForEach(["once","daily","weekdays","weekends"], id: \.self) { Text($0.capitalized) }
                        }
                        TextField("Optional playlist", text: $music)
                    }
                    Button("Add \(kind)") {
                        let format = DateFormatter()
                        format.locale = Locale(identifier: "en_US_POSIX")
                        format.dateFormat = kind == "alarm" ? "HH:mm" : "yyyy-MM-dd HH:mm"
                        request(["action":kind,"at":format.string(from: time),"days":days,"music":music,"seconds":minutes*60,"label":label])
                    }.disabled(kind == "reminder" && label.isEmpty)
                }
            }
        }.disabled(busy).navigationTitle("Schedule")
            .alert(item: $removing) { item in
                Alert(title: Text("Cancel this \(item.kind)?"), primaryButton: .destructive(Text("Remove")) {
                    request(["action":"cancel","ident":item.id])
                }, secondaryButton: .cancel())
            }
    }

    private func request(_ body: [String: Any]? = nil) {
        guard !busy, host.allSatisfy({ $0.isLetter || $0.isNumber || ".-:".contains($0) }),
              let url = URL(string: "https://"+host+"/v1/schedule"), url.host != nil else {
            status = "Enter a hostname and optional port."; return
        }
        busy = true
        status = ""
        Task {
            defer { busy = false }
            do {
                var req = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData)
                req.setValue("Bearer "+token, forHTTPHeaderField: "Authorization")
                if let body {
                    req.httpMethod = "POST"
                    req.setValue("application/json", forHTTPHeaderField: "Content-Type")
                    req.httpBody = try JSONSerialization.data(withJSONObject: body)
                }
                let (bytes, response) = try await SpeakerTrust.session.data(for: req)
                guard (response as? HTTPURLResponse)?.statusCode == 200 else {
                    status = "Check the bridge token, date and schedule details."; return
                }
                items = try JSONDecoder().decode([ScheduledItem].self, from: bytes)
                connected = true
            } catch { status = error.localizedDescription }
        }
    }
}
