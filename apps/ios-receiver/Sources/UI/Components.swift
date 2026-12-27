import SwiftUI

/// Translucent card used for every panel floating over the preview.
struct Panel<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        content
            .padding(12)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(.white.opacity(0.08)))
    }
}

/// One "label ...... value" row of the diagnostics panel.
struct MetricRow: View {
    let label: String
    let value: String
    var highlight: Color?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(label)
                .foregroundStyle(.secondary)
            Spacer(minLength: 6)
            Text(value)
                .monospacedDigit()
                .foregroundStyle(highlight ?? .primary)
                .multilineTextAlignment(.trailing)
        }
        .font(.caption)
        .accessibilityElement(children: .combine)
    }
}

struct SectionLabel: View {
    let text: String

    var body: some View {
        Text(text.uppercased())
            .font(.caption2.weight(.semibold))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 4)
    }
}

enum Format {
    static func percent(_ value: Double, digits: Int = 1) -> String {
        String(format: "%.\(digits)f %%", value * 100)
    }

    static func megabits(_ bitsPerSecond: Double) -> String {
        String(format: "%.2f Mbit/s", bitsPerSecond / 1_000_000)
    }

    static func seconds(_ value: Double) -> String {
        String(format: "%.2f s", value)
    }

    static func shutter(_ seconds: Double) -> String {
        guard seconds > 0 else { return "–" }
        return seconds >= 1 ? String(format: "%.1f s", seconds) : String(format: "1/%.0f s", 1 / seconds)
    }

    static func bytes(_ value: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(clamping: value), countStyle: .file)
    }

    static func thermal(_ state: ProcessInfo.ThermalState) -> (String, Color?) {
        switch state {
        case .nominal: ("nominal", nil)
        case .fair: ("fair", nil)
        case .serious: ("serious", .orange)
        case .critical: ("critical", .red)
        @unknown default: ("unknown", nil)
        }
    }
}
