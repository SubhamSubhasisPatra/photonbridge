import SwiftUI

/// Everything measured, labelled as what it is. Rates that only exist after
/// a verified transfer stay hidden until then.
struct DiagnosticsPanel: View {
    @Environment(ReceiverModel.self) private var model

    var body: some View {
        let status = model.status
        let stats = model.stats
        Panel {
            ScrollView {
                VStack(spacing: 5) {
                    DiagnosticCaptureControls()

                    SectionLabel(text: "Capture")
                    MetricRow(label: "Delivered buffer", value: stats.delivered.isKnown ? "\(stats.delivered.summary), \(stats.delivered.planeCount) planes" : "–")
                    if let active = model.activeFormat {
                        MetricRow(label: "Capture format", value: "\(active.format.dimensionsText), asked \(active.outputPixelFormat)")
                        MetricRow(label: "Frame rate set", value: "\(FormatInfo.fps(active.fps)) fps" + (active.fps < active.targetFPS ? " (asked \(FormatInfo.fps(active.targetFPS)))" : ""),
                                  highlight: active.fps < active.targetFPS ? .yellow : nil)
                        MetricRow(label: "Sensor readout", value: active.format.isBinned ? "binned" : "unbinned")
                        MetricRow(label: "Field of view", value: String(format: "%.1f°", active.format.fieldOfView))
                        MetricRow(label: "Colour / HDR", value: "\(active.colorSpace), HDR \(active.videoHDREnabled ? "on" : "off")")
                        MetricRow(label: "Distortion correction", value: active.geometricDistortionCorrectionEnabled ? "on" : "off")
                    } else {
                        MetricRow(label: "Capture format", value: "–")
                    }
                    if let note = model.selectionNote {
                        Text(note)
                            .font(.caption2)
                            .foregroundStyle(.yellow)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    MetricRow(label: "Capture fps (measured)", value: String(format: "%.1f", stats.captureFPS))
                    MetricRow(label: "Decoded fps", value: String(format: "%.1f", stats.decodeFPS))
                    MetricRow(label: "Decode time per frame", value: String(format: "%.1f ms (max %.1f)", stats.msPerFrame, stats.msPerFrameMax))
                    MetricRow(label: "Frames dropped by capture", value: stats.framesDropped == 0 ? "0" : "\(stats.framesDropped) (\(stats.lastDropReason))",
                              highlight: stats.framesDropped > 0 ? .yellow : nil)
                    if stats.framesRejected > 0 {
                        MetricRow(label: "Frames rejected", value: "\(stats.framesRejected) (\(stats.lastError))", highlight: .red)
                    }
                    MetricRow(label: "Exposure in use", value: "\(Format.shutter(model.live.exposureSeconds)), ISO \(String(format: "%.0f", model.live.iso))")
                    MetricRow(label: "Lens position", value: String(format: "%.3f", model.live.lensPosition))
                    let thermal = Format.thermal(model.thermalState)
                    MetricRow(label: "Thermal state", value: thermal.0, highlight: thermal.1)

                    SectionLabel(text: "Channel")
                    MetricRow(label: "Frames seen / locked", value: "\(status.framesSeen) / \(status.framesLocked)")
                    MetricRow(label: "Tile success rate", value: status.tileSuccessRate.map { Format.percent($0) } ?? "–")
                    MetricRow(label: "Tiles ok / failed", value: "\(status.tilesOK) / \(status.tilesFailed)")
                    MetricRow(label: "Display-frame loss", value: status.displayFramesSeen > 0 ? Format.percent(status.displayFrameLoss) : "–")
                    MetricRow(label: "Channel byte error rate", value: status.codedBytes > 0 ? String(format: "%.4f %%", status.channelByteErrorRate * 100) : "–")
                    MetricRow(label: "Camera px per display px", value: status.scale > 0 ? String(format: "%.2f", status.scale) : "–")
                    MetricRow(label: "Camera px per cell", value: status.pixelsPerCell.map { String(format: "%.1f (needs %.1f)", $0, CellDensity.minimumPixelsPerCell) } ?? "–",
                              highlight: (status.pixelsPerCell ?? .infinity) < CellDensity.minimumPixelsPerCell ? .red : nil)
                    MetricRow(label: "Detected profile", value: profileText(status))
                    MetricRow(label: "Duplicate packets", value: "\(status.packetsDuplicate)")

                    if status.isTestPattern {
                        SectionLabel(text: "Test pattern")
                        MetricRow(label: "Verified test bytes/s", value: String(format: "%.0f (last 2 s)", stats.testBytesPerSecond))
                        MetricRow(label: "Verified test bytes", value: "\(status.testBytes)")
                        MetricRow(label: "Test tiles ok / bad", value: "\(status.testTilesOK) / \(status.testTilesBad)", highlight: status.testTilesBad > 0 ? .yellow : nil)
                    }

                    if status.state == .complete {
                        SectionLabel(text: "Completed transfer")
                        MetricRow(label: "Files", value: "\(status.files)")
                        MetricRow(label: "Bytes", value: "\(status.fileBytes)")
                        MetricRow(label: "Transfer seconds", value: Format.seconds(status.transferSeconds))
                        MetricRow(label: "Transport Mbit/s", value: Format.megabits(status.transportBitsPerSecond))
                        MetricRow(label: "Verified goodput Mbit/s", value: Format.megabits(status.goodputBitsPerSecond))
                    }

                    Text(model.coreVersion)
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                }
            }
            .scrollIndicators(.hidden)
        }
    }

    private func profileText(_ status: ReceiverStatus) -> String {
        guard status.hasDescriptor else { return "–" }
        return "cell \(status.cellPx) px, \(status.modulationName), RS parity \(status.rsParity)"
    }
}

/// "Save diagnostic capture": the next frames exactly as the decoder got
/// them, for replay on the computer. Part of release builds on purpose.
private struct DiagnosticCaptureControls: View {
    @Environment(ReceiverModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionLabel(text: "Diagnostic capture")
            Button {
                model.saveDiagnosticCapture(spread: false)
            } label: {
                Label("Save diagnostic capture (8 frames)", systemImage: "record.circle")
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityIdentifier("saveDiagnosticCapture")
            Button {
                model.saveDiagnosticCapture(spread: true)
            } label: {
                Label("Save spread capture (every 6th frame)", systemImage: "square.stack.3d.down.right")
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            if model.captureBusy {
                ProgressView()
                    .controlSize(.small)
            }
            if let message = model.captureMessage {
                Text(message)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("captureMessage")
            }
            if let url = model.lastCaptureURL {
                ShareLink(item: url) {
                    Label("Share \(url.lastPathComponent)", systemImage: "square.and.arrow.up")
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            Text("About 12 MB per 4K frame. Aim at the transmitting screen first, at the distance that fails.")
                .font(.caption2)
                .foregroundStyle(.tertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(.caption)
        .buttonStyle(.bordered)
        .controlSize(.small)
        .disabled(model.captureBusy)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
