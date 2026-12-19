import SwiftUI

extension Color {
    static let ink = Color(UIColor { trait in
        trait.userInterfaceStyle == .dark ? UIColor(red: 0.043, green: 0.076, blue: 0.09, alpha: 1)
            : UIColor(red: 0.95, green: 0.96, blue: 0.947, alpha: 1)
    })
    static let ice = Color(UIColor { trait in
        trait.userInterfaceStyle == .dark ? UIColor(red: 0.22, green: 0.82, blue: 0.96, alpha: 1)
            : UIColor(red: 0, green: 0.4, blue: 0.49, alpha: 1)
    })
    static let paper = Color(UIColor { $0.userInterfaceStyle == .dark ?
        UIColor(red: 0.085, green: 0.124, blue: 0.14, alpha: 1) : .white })
}

extension View {
    func panel(_ inset: CGFloat = 18) -> some View {
        padding(inset).frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.paper, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 24, style: .continuous).stroke(.primary.opacity(0.07)))
    }

    func primaryAction() -> some View {
        buttonStyle(.borderedProminent).buttonBorderShape(.capsule)
            .controlSize(.large).foregroundStyle(Color.ink).tint(.ice)
    }

    func badgeStyle(_ color: Color = .ice) -> some View {
        font(.caption.weight(.medium)).foregroundStyle(color == .secondary ? Color.primary.opacity(0.76) : color)
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background(color.opacity(0.1), in: Capsule())
    }
}

struct SignalBars: View {
    let rssi: Int
    private var level: Int { rssi >= 0 ? 0 : rssi >= -55 ? 4 : rssi >= -67 ? 3 : rssi >= -80 ? 2 : 1 }
    var body: some View {
        HStack(alignment: .bottom, spacing: 2) {
            ForEach(0..<4) { i in
                Capsule().fill(i < level ? Color.ice : .secondary.opacity(0.25))
                    .frame(width: 3, height: CGFloat(5 + 3*i))
            }
        }.accessibilityLabel(level == 0 ? "Signal unknown" : "Signal strength \(level) of 4")
    }
}

// Layered ridgelines reflected in still water.
struct Landscape: View {
    var body: some View {
        Canvas { context, size in
            let w = size.width, h = size.height
            for i in 0..<4 {
                let d = CGFloat(i)
                var ridge = Path()
                ridge.move(to: CGPoint(x: 0, y: h*(0.32 + d*0.13)))
                ridge.addCurve(to: CGPoint(x: w*0.55, y: h*(0.68 + d*0.045)),
                               control1: CGPoint(x: w*0.23, y: h*(0.19+d*0.18)),
                               control2: CGPoint(x: w*0.29, y: h*(0.84-d*0.04)))
                ridge.addCurve(to: CGPoint(x: w, y: h*(0.23+d*0.16)),
                               control1: CGPoint(x: w*0.75, y: h*(0.48+d*0.12)),
                               control2: CGPoint(x: w*0.83, y: h*(0.25+d*0.2)))
                ridge.addLine(to: CGPoint(x: w, y: h))
                ridge.addLine(to: CGPoint(x: 0, y: h))
                context.fill(ridge, with: .linearGradient(Gradient(colors: [.ice.opacity(0.12), .clear]),
                    startPoint: CGPoint(x: 0, y: h*(0.25+d*0.15)), endPoint: CGPoint(x: 0, y: h)))
            }
        }.accessibilityHidden(true)
    }
}

struct Invoke: View {
    let name: String
    var light: Color = .ice
    var height: CGFloat = 116

    var body: some View {
        Canvas { ctx, _ in
            ctx.scaleBy(x: height/160, y: height/160)
            let white = name.localizedCaseInsensitiveContains("white")
            let tones: [Double] = white ? [0.54,0.87,1,0.77,0.53] : [0.12,0.32,0.23,0.08,0.18]
            let metal = GraphicsContext.Shading.linearGradient(Gradient(colors: tones.map { Color(white: $0) }),
                startPoint: .zero, endPoint: CGPoint(x: 80, y: 0))
            var body = Path()
            body.move(to: CGPoint(x: 8, y: 10))
            body.addLine(to: CGPoint(x: 0, y: 148))
            body.addCurve(to: CGPoint(x: 80, y: 148), control1: CGPoint(x: 0, y: 163), control2: CGPoint(x: 80, y: 163))
            body.addLine(to: CGPoint(x: 72, y: 10))
            body.closeSubpath()
            ctx.fill(body, with: metal)
            ctx.stroke(body, with: .color(.white.opacity(0.32)), lineWidth: 0.7)
            var mesh = Path()
            for row in 0..<43 {
                for col in 0..<25 {
                    let x = CGFloat(3*col + 4) + (row.isMultiple(of: 2) ? 0 : 1.5)
                    let y = CGFloat(26 + row*3) - pow((x-40)/16, 2)
                    if abs(x-40) < 30 + y/18 {
                        mesh.addEllipse(in: CGRect(x: x, y: y, width: 1.65, height: 1.65))
                    }
                }
            }
            ctx.fill(mesh, with: .color(.black.opacity(0.54)))
            let rim = Path(ellipseIn: CGRect(x: 8, y: 1, width: 64, height: 18))
            ctx.fill(rim, with: .color(Color(white: 0.1)))
            ctx.stroke(rim, with: metal, lineWidth: 2)
            ctx.addFilter(.shadow(color: light, radius: 4))
            ctx.stroke(Path(ellipseIn: CGRect(x: 12, y: 3, width: 56, height: 13)),
                       with: .color(light), lineWidth: 2)
        }.frame(width: height/2, height: height).drawingGroup().accessibilityHidden(true)
    }
}
