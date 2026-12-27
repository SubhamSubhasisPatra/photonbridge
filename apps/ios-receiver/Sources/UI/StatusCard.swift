import SwiftUI

/// The always-visible summary: state, real progress, symbols, tiles, session.
struct StatusCard: View {
    @Environment(ReceiverModel.self) private var model
    let isPortrait: Bool

    private var state: ReceiverState {
        // The final states come from the cumulative status; per-frame
        // updates stop once the engine halts.
        model.status.state.isFinal ? model.status.state : model.frame.state
    }

    var body: some View {
        let status = model.status
        Panel {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Image(systemName: icon)
                        .font(.title3)
                        .foregroundStyle(tint)
                        .symbolEffect(.pulse, isActive: state == .searching && model.cameraState == .running)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(title)
                            .font(.headline)
                        Text(subtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                    Spacer(minLength: 0)
                }

                if status.isTestPattern, state == .receiving {
                    // No object is in transit in channel-measurement mode,
                    // so there is no progress to show.
                    MetricRow(label: "Verified test bytes/s", value: String(format: "%.0f", model.stats.testBytesPerSecond))
                    MetricRow(label: "Test tiles ok / bad", value: "\(status.testTilesOK) / \(status.testTilesBad)")
                } else {
                    // Driven only by the decoder's own progress figure.
                    ProgressView(value: Double(min(max(progressValue, 0), 1)))
                        .tint(tint)
                    HStack {
                        Text(Format.percent(Double(progressValue), digits: 1))
                            .monospacedDigit()
                        Spacer()
                        Text("Symbols \(status.symbolsReceived) / \(status.symbolsNeeded)")
                            .monospacedDigit()
                    }
                    .font(.caption)
                }

                HStack {
                    Text("Tiles this frame \(model.frame.tilesOK)/\(model.frame.tilesTotal)")
                        .monospacedDigit()
                    Spacer()
                    Text(status.state == .searching ? "Session –" : "Session \(status.sessionHex)")
                        .monospaced()
                }
                .font(.caption)
                .foregroundStyle(.secondary)

                CaptureLine()

                if tooDense {
                    Label("Too dense for this distance: move closer, hold the phone in landscape, or pick a larger-cell profile on the computer", systemImage: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("tooDenseHint")
                }
                if model.frame.alreadyReceived, state == .searching {
                    Label("This transfer was already received. Start a new one on the computer to receive again.", systemImage: "checkmark.circle")
                        .font(.caption)
                        .foregroundStyle(.yellow)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("alreadyReceivedHint")
                }
                if let note = model.controlsNote, model.cameraState == .running, !state.isFinal {
                    Text(note)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if state == .failed {
                    Text(model.failureMessage ?? "The transfer could not be verified.")
                        .font(.caption)
                        .foregroundStyle(.red)
                    Button("Try again") {
                        model.receiveAnother()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                } else if state == .complete {
                    HStack {
                        if model.completed != nil {
                            Button("Show results") {
                                model.showResults = true
                            }
                            .buttonStyle(.borderedProminent)
                        }
                        Button("Receive another") {
                            model.receiveAnother()
                        }
                        .buttonStyle(.bordered)
                    }
                    .controlSize(.small)
                } else if state == .searching, model.cameraState == .running, isPortrait, !tooDense {
                    // Portrait decodes too (all four rotations are tried);
                    // it just spends the short side of the sensor on the frame.
                    Label("Landscape gives about 1.8x more pixels per cell.", systemImage: "rectangle.landscape.rotate")
                        .font(.caption)
                        .foregroundStyle(.yellow)
                }
                if !model.decoderAvailable {
                    Text("The decoder could not be created.")
                        .font(.caption)
                        .foregroundStyle(.red)
                }
            }
        }
        .accessibilityElement(children: .contain)
    }

    /// Locked, but each data cell covers too few camera pixels to be read.
    private var tooDense: Bool {
        guard model.frame.locked, !state.isFinal, let density = model.status.pixelsPerCell else { return false }
        return density < CellDensity.minimumPixelsPerCell
    }

    private var progressValue: Float {
        model.status.state.isFinal ? model.status.progress : model.frame.progress
    }

    private var title: String {
        switch state {
        case .searching: "Searching"
        case .receiving: model.status.isTestPattern ? "Receiving test pattern" : "Receiving"
        case .complete: "Verified · Complete"
        case .failed: "Failed"
        }
    }

    private var subtitle: String {
        switch state {
        case .searching:
            switch model.cameraState {
            case .running:
                if model.frame.alreadyReceived {
                    "Frame found, but this transfer was already received"
                } else if model.frame.locked {
                    model.frame.tilesOK > 0 ? "Frame found, waiting for data" : "Frame found, but nothing decodes yet"
                } else {
                    "Point the camera at the PhotonBridge window"
                }
            case .unavailable: "No camera on this device"
            case .denied: "Camera access is off"
            case .interrupted(let reason): reason
            case .failed(let reason): reason
            case .starting, .idle: "Starting the camera"
            }
        case .receiving:
            model.frame.locked
                ? (model.frame.tilesOK > 0 ? "Locked, decoding" : "Locked, nothing decodes in this frame")
                : "Lock lost: re-aim at the screen"
        case .complete: model.completed?.message ?? "Every file passed its SHA-256 check"
        case .failed: "Reassembled, but verification failed"
        }
    }

    private var icon: String {
        switch state {
        case .searching: "viewfinder"
        case .receiving: "arrow.down.circle.fill"
        case .complete: "checkmark.seal.fill"
        case .failed: "xmark.octagon.fill"
        }
    }

    private var tint: Color {
        switch state {
        case .searching: model.frame.locked ? .yellow : .secondary
        case .receiving: model.frame.locked && model.frame.tilesOK > 0 ? .green : .yellow
        case .complete: .green
        case .failed: .red
        }
    }
}

/// One always-visible line about what the camera really delivers and how the
/// decoder keeps up, built from the last delivered buffer. Red, with the
/// reason, as soon as frames are being rejected.
private struct CaptureLine: View {
    @Environment(ReceiverModel.self) private var model

    var body: some View {
        let stats = model.stats
        let rejecting = stats.framesRejected > 0
        VStack(alignment: .leading, spacing: 2) {
            Text(line(stats))
                .font(.caption2.monospacedDigit())
                .foregroundStyle(rejecting ? Color.red : Color.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("captureLine")
            if rejecting {
                Text("Frames are being rejected: \(stats.lastError.isEmpty ? "unknown reason" : stats.lastError)")
                    .font(.caption2)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            } else if stats.framesDropped > 0, stats.captureFPS > 0, stats.decodeFPS < stats.captureFPS * 0.5 {
                Text("The decoder keeps up with fewer than half the frames (\(stats.lastDropReason)). Try 30 fps or 1080p in Camera controls.")
                    .font(.caption2)
                    .foregroundStyle(.yellow)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func line(_ stats: CaptureStats) -> String {
        var parts = [stats.delivered.summary]
        if stats.delivered.isKnown {
            parts.append(String(format: "cap %.0f fps", stats.captureFPS))
            parts.append(String(format: "dec %.0f fps", stats.decodeFPS))
            parts.append(String(format: "%.0f ms", stats.msPerFrame))
        }
        if model.frame.locked, let density = model.status.pixelsPerCell {
            parts.append(String(format: "%.1f px/cell", density))
        } else {
            parts.append("– px/cell")
        }
        parts.append("rejected \(stats.framesRejected)")
        return parts.joined(separator: " · ")
    }
}
