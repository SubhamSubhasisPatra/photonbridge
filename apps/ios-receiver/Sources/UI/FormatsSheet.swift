import SwiftUI
import UIKit

/// Every format the device reports, so the real capabilities of the phone in
/// hand can be read off and recorded.
struct FormatsSheet: View {
    @Environment(ReceiverModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var only8Bit = false
    @State private var copied = false

    private var shown: [FormatInfo] {
        only8Bit ? model.formats.filter { $0.pixelFormat == FormatInfo.fourCC420f || $0.pixelFormat == FormatInfo.fourCC420v } : model.formats
    }

    private var report: String {
        var lines = ["PhotonBridge capture formats (\(model.formats.count)) as reported by builtInWideAngleCamera, back"]
        if let active = model.activeFormat {
            lines.append("Active: #\(active.format.id) \(active.summary)")
        }
        if let mm = model.capabilities.minimumFocusDistanceMM {
            lines.append("minimumFocusDistance: \(mm) mm")
        }
        lines.append(contentsOf: model.formats.map(\.reportLine))
        return lines.joined(separator: "\n")
    }

    var body: some View {
        NavigationStack {
            List {
                if model.formats.isEmpty {
                    ContentUnavailableView("No formats", systemImage: "camera.badge.ellipsis", description: Text("The camera has not been opened, so there is nothing to list."))
                } else {
                    Section {
                        Toggle("Only 8-bit 420f / 420v", isOn: $only8Bit)
                    } footer: {
                        Text("Read from device.formats at run time. \(shown.count) of \(model.formats.count) shown.")
                    }
                    Section {
                        ForEach(shown) { format in
                            row(format)
                        }
                    }
                }
            }
            .navigationTitle("Formats")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
                ToolbarItemGroup(placement: .primaryAction) {
                    Button(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc") {
                        UIPasteboard.general.string = report
                        copied = true
                    }
                    .disabled(model.formats.isEmpty)
                    ShareLink(item: report) {
                        Label("Share", systemImage: "square.and.arrow.up")
                    }
                    .disabled(model.formats.isEmpty)
                }
            }
        }
    }

    private func row(_ format: FormatInfo) -> some View {
        let isActive = model.activeFormat?.format.id == format.id
        return VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(format.dimensionsText)
                    .font(.body.weight(.semibold))
                    .monospacedDigit()
                Text(format.frameRateText)
                    .monospacedDigit()
                Spacer()
                if isActive {
                    Text("ACTIVE")
                        .font(.caption2.weight(.bold))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.accentColor.opacity(0.25), in: Capsule())
                }
            }
            Text("\(format.pixelFormatDescription) · FOV \(String(format: "%.1f°", format.fieldOfView)) · \(format.isBinned ? "binned" : "unbinned")\(format.isHDRSupported ? " · video HDR capable" : "")")
                .font(.caption)
                .foregroundStyle(.secondary)
            Text("ISO \(String(format: "%.0f–%.0f", format.minISO, format.maxISO)) · shortest shutter \(Format.shutter(format.minExposureSeconds)) · #\(format.id)")
                .font(.caption2)
                .foregroundStyle(.tertiary)
        }
        .accessibilityElement(children: .combine)
    }
}
