import Foundation

enum Fmt {
    static func bytes(_ count: UInt64) -> String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .file
        formatter.allowedUnits = [.useBytes, .useKB, .useMB, .useGB, .useTB]
        return formatter.string(fromByteCount: Int64(clamping: count))
    }

    static func count(_ value: UInt64, _ singular: String, _ plural: String) -> String {
        "\(grouped(value)) \(value == 1 ? singular : plural)"
    }

    static func grouped(_ value: UInt64) -> String {
        let formatter = NumberFormatter()
        formatter.numberStyle = .decimal
        return formatter.string(from: NSNumber(value: value)) ?? "\(value)"
    }

    /// Bits per second with decimal prefixes (1 Mbit/s = 1,000,000 bit/s).
    static func bitrate(_ bitsPerSecond: Double) -> String {
        switch bitsPerSecond {
        case 1e9...: return String(format: "%.2f Gbit/s", bitsPerSecond / 1e9)
        case 1e6...: return String(format: "%.2f Mbit/s", bitsPerSecond / 1e6)
        case 1e3...: return String(format: "%.1f kbit/s", bitsPerSecond / 1e3)
        default: return String(format: "%.0f bit/s", bitsPerSecond)
        }
    }

    static func duration(_ seconds: Double) -> String {
        guard seconds.isFinite, seconds >= 0 else { return "—" }
        if seconds < 10 { return String(format: "%.1f s", seconds) }
        let total = Int(seconds.rounded())
        let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60)
        if h > 0 { return "\(h) h \(m) min" }
        if m > 0 { return "\(m) min \(s) s" }
        return "\(s) s"
    }

    static func fps(_ value: Double) -> String {
        abs(value - value.rounded()) < 0.005 ? String(format: "%.0f", value) : String(format: "%.2f", value)
    }

    static func multiple(_ value: Double) -> String {
        abs(value - value.rounded()) < 0.005 ? String(format: "%.0f×", value) : String(format: "%.1f×", value)
    }
}
