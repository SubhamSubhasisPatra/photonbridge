import AppKit
import PhotonCore
import SwiftUI

struct ControlView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        Form {
            sourceSection
            linkSection
            displaySection
            if let prepared = model.prepared {
                sessionSection(prepared)
            }
            if let live = model.live {
                liveSection(live)
            }
        }
        .formStyle(.grouped)
        .safeAreaInset(edge: .bottom, spacing: 0) { footer }
        .overlay {
            if model.isDropTargeted {
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(Color.accentColor, lineWidth: 3)
                    .padding(4)
                    .allowsHitTesting(false)
            }
        }
        .frame(minWidth: 560, minHeight: 520)
    }

    // MARK: Source

    private var sourceSection: some View {
        Section {
            Picker("Send", selection: $model.mode) {
                ForEach(SourceMode.allCases) { mode in
                    Text(mode.rawValue).tag(mode)
                }
            }
            .pickerStyle(.segmented)
            .disabled(model.settingsLocked)

            if model.mode == .files {
                if model.items.isEmpty {
                    dropPlaceholder
                } else {
                    itemList
                }
                HStack {
                    Button("Add Files…") { model.presentOpenPanel(folders: false) }
                    Button("Add Folder…") { model.presentOpenPanel(folders: true) }
                    Spacer()
                    Button("Clear") { model.clearItems() }
                        .disabled(model.items.isEmpty)
                }
                .disabled(model.settingsLocked)
                LabeledContent("Selection", value: model.selectionSummary)
            } else {
                Text("Sends verifiable test tiles instead of files, so the receiver can measure the channel "
                    + "(tile and byte error rates) for the chosen profile. Nothing is transferred.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } header: {
            Text("Source")
        }
    }

    private var dropPlaceholder: some View {
        VStack(spacing: 6) {
            Image(systemName: "square.and.arrow.down.on.square")
                .font(.system(size: 26, weight: .light))
                .foregroundStyle(model.isDropTargeted ? Color.accentColor : Color.secondary)
            Text("Drop files or folders here")
                .font(.headline)
            Text("Folders are sent with everything inside them.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, minHeight: 96)
        .padding(.vertical, 6)
        .background {
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(style: StrokeStyle(lineWidth: 1.5, dash: [6, 4]))
                .foregroundStyle(model.isDropTargeted ? Color.accentColor : Color.secondary.opacity(0.5))
        }
    }

    private var itemList: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(model.items) { item in
                    ItemRow(item: item, summary: model.itemSummaries[item.id], locked: model.settingsLocked) {
                        model.remove(item)
                    }
                    if item.id != model.items.last?.id {
                        Divider()
                    }
                }
            }
        }
        .frame(maxHeight: 176)
    }

    // MARK: Optical link

    private var linkSection: some View {
        Section {
            Picker("Optical profile", selection: $model.profileName) {
                ForEach(model.profiles) { profile in
                    Text(profile.name).tag(profile.name)
                }
            }
            .disabled(model.settingsLocked)
            if let summary = model.selectedProfile?.summary, !summary.isEmpty {
                Text(summary)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Picker("Error correction", selection: $model.rsParity) {
                ForEach(AppModel.parityChoices, id: \.self) { parity in
                    Text(parity < 0 ? "Profile default" : "\(parity) Reed–Solomon parity bytes").tag(parity)
                }
            }
            .disabled(model.settingsLocked)

            Picker("Data frame rate", selection: $model.dataFPS) {
                ForEach(AppModel.fpsChoices, id: \.self) { fps in
                    Text(frameRateTitle(fps)).tag(fps)
                }
            }
            .disabled(model.isRunning)

            Picker("Pixel scale", selection: $model.pixelScale) {
                ForEach(AppModel.pixelScaleChoices, id: \.self) { scale in
                    Text(scale == 0 ? "Automatic (\(model.magnification(for: model.selectedDisplay))×)"
                         : scale == 1 ? "1× — one frame pixel per screen pixel" : "\(scale)× — larger cells, less data")
                        .tag(scale)
                }
            }
            .disabled(model.settingsLocked)
            .help("How many screen pixels show one frame pixel. Retina screens need 2× or more: their pixels are too small for a phone camera to tell apart. "
                + "The safe and sturdy profiles size their cells from the frame, not from pixels, so their cells stay about as large at every scale.")

            Picker("Stop after", selection: $model.stopAfter) {
                ForEach(AppModel.stopAfterChoices, id: \.self) { multiple in
                    Text(multiple == 0 ? "Until stopped" : "\(Fmt.multiple(multiple)) the source data").tag(multiple)
                }
            }
            .disabled(model.isRunning || !model.stopAfterApplies)
        } header: {
            Text("Optical Link")
        }
    }

    private func frameRateTitle(_ fps: Int) -> String {
        let refreshes = 60 / fps
        return "\(fps) fps — every \(refreshes == 1 ? "refresh" : "\(refreshes) refreshes") at 60 Hz"
    }

    // MARK: Display

    private var displaySection: some View {
        Section {
            Picker("Transmit on", selection: $model.displayID) {
                ForEach(model.displays) { display in
                    Text(display.menuTitle).tag(display.id)
                }
            }
            .disabled(model.settingsLocked)
            ForEach(model.warnings) { warning in
                Label {
                    Text(warning.text)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: warning.severity == .blocking ? "xmark.octagon.fill" : "exclamationmark.triangle.fill")
                        .foregroundStyle(warning.severity == .blocking ? Color.red : Color.yellow)
                }
            }
        } header: {
            Text("Display")
        } footer: {
            Text("The code is drawn pixel for pixel in a black full-screen window above the menu bar and Dock. "
                + "Press Esc or click on that screen to stop.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // MARK: Session

    private func sessionSection(_ prepared: PreparedSession) -> some View {
        let info = prepared.info
        let fps = model.effectiveFPS
        return Section {
            LabeledContent("Session ID") {
                Text("0x\(prepared.session.sessionIDHex)")
                    .font(.body.monospaced())
                    .textSelection(.enabled)
            }
            LabeledContent("Active region", value: regionText(info))
            if prepared.mode == .files {
                LabeledContent("Archive size", value: archiveText(info))
                LabeledContent("One pass") {
                    Text("\(Fmt.duration(Double(info.frames_per_pass) / fps)) — "
                        + "\(Fmt.grouped(info.frames_per_pass)) frames at \(Fmt.fps(fps)) fps")
                }
            }
            LabeledContent("Raw optical bitrate", value: Fmt.bitrate(Double(info.raw_bits_per_frame) * fps))
            LabeledContent("Max transport bitrate",
                           value: Fmt.bitrate(Double(info.payload_bytes_per_frame) * 8 * fps))
            LabeledContent("Coding", value: codingText(info))
        } header: {
            Text(prepared.mode == .files ? "Prepared Session" : "Prepared Test Pattern")
        } footer: {
            Text("Both bitrates are upper bounds of the link at \(Fmt.fps(fps)) data frames per second — what would "
                + "cross if the camera captured and decoded every frame. They are not achieved throughput; only "
                + "the receiver can measure that.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func regionText(_ info: PbTxInfo) -> String {
        guard let display = model.selectedDisplay else { return "\(info.width) × \(info.height) px" }
        let scale = model.prepared?.magnification ?? 1
        let (shownWidth, shownHeight) = (Int(info.width) * scale, Int(info.height) * scale)
        let region = scale == 1 ? "\(info.width) × \(info.height) px"
            : "\(info.width) × \(info.height) frame shown at \(scale)× (\(shownWidth) × \(shownHeight) px)"
        if display.pixelWidth == shownWidth, display.pixelHeight == shownHeight {
            return region + " (the whole screen)"
        }
        return region + ", centred on \(display.pixelWidth) × \(display.pixelHeight) px"
    }

    private func archiveText(_ info: PbTxInfo) -> String {
        var text = "\(Fmt.bytes(info.object_len)) — original \(Fmt.bytes(info.file_bytes))"
            + " in \(Fmt.count(UInt64(info.files), "file", "files"))"
        if info.file_bytes > 0 {
            text += String(format: " (%.0f %%)", Double(info.object_len) / Double(info.file_bytes) * 100)
        }
        return text
    }

    private func codingText(_ info: PbTxInfo) -> String {
        var parts = ["\(info.tiles) tiles/frame"]
        if info.symbol_size > 0 { parts.append("\(info.symbol_size)-byte symbols") }
        parts.append("RS parity \(info.rs_parity)")
        parts.append("cell \(info.cell_px) px")
        return parts.joined(separator: " · ")
    }

    // MARK: Live

    private func liveSection(_ live: TransmissionEngine.Snapshot) -> some View {
        Section {
            LabeledContent("Data frames shown") {
                Text(Fmt.grouped(live.dataFrames)).monospacedDigit()
            }
            LabeledContent("Presentation rate") {
                Text(presentationText(live)).monospacedDigit()
            }
            LabeledContent("Late frames") {
                Text(lateText(live))
                    .monospacedDigit()
                    .foregroundStyle(live.lateFrames > 0 ? Color.orange : Color.primary)
            }
            LabeledContent("Dropped refreshes") {
                Text(Fmt.grouped(live.droppedRefreshes))
                    .monospacedDigit()
                    .foregroundStyle(live.droppedRefreshes > 0 ? Color.orange : Color.primary)
            }
            LabeledContent("Stream sent") {
                Text(model.streamSentText(frames: live.dataFrames)).monospacedDigit()
            }
            LabeledContent("Elapsed") {
                Text(Fmt.duration(live.elapsed)).monospacedDigit()
            }
            ForEach(model.runNotes, id: \.self) { note in
                Label(note, systemImage: "exclamationmark.triangle.fill")
                    .font(.callout)
                    .symbolRenderingMode(.multicolor)
            }
        } header: {
            Text(model.isRunning ? "Transmitting" : "Last Transmission")
        } footer: {
            Text("The link is one-way: the transmitter gets no feedback and cannot know what the receiver has "
                + "decoded. Watch the receiver for completion.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func presentationText(_ live: TransmissionEngine.Snapshot) -> String {
        guard model.isRunning, live.measuredDataFPS > 0 else {
            if live.elapsed > 0, !model.isRunning {
                return String(format: "%.2f data fps average", Double(live.dataFrames) / live.elapsed)
            }
            return "measuring…"
        }
        var text = String(format: "%.2f data fps (target %@)", live.measuredDataFPS, Fmt.fps(model.effectiveFPS))
        if live.measuredRefreshHz > 0 {
            text += String(format: " · display %.1f Hz", live.measuredRefreshHz)
        }
        if !live.presentationTimestampsAvailable {
            text += " · from display-link time"
        }
        return text
    }

    private func lateText(_ live: TransmissionEngine.Snapshot) -> String {
        guard live.lateFrames > 0 else { return "0" }
        return "\(Fmt.grouped(live.lateFrames)) (held \(Fmt.grouped(live.lateRefreshes)) extra "
            + "refresh\(live.lateRefreshes == 1 ? "" : "es"); render max \(String(format: "%.1f", live.maxRenderMs)) ms)"
    }

    // MARK: Footer

    private var footer: some View {
        VStack(spacing: 0) {
            Divider()
            HStack(spacing: 12) {
                statusView
                Spacer(minLength: 12)
                if model.isRunning {
                    Button("Stop") { model.stop() }
                        .keyboardShortcut(.cancelAction)
                        .controlSize(.large)
                } else {
                    Button("Prepare") { model.prepare() }
                        .controlSize(.large)
                        .disabled(!model.canPrepare)
                        .modifier(DefaultActionIf(model.prepared == nil))
                    Button("Start") { model.start() }
                        .controlSize(.large)
                        .disabled(!model.canStart)
                        .modifier(DefaultActionIf(model.prepared != nil))
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
        }
        .background(.bar)
    }

    @ViewBuilder
    private var statusView: some View {
        if let error = model.errorMessage {
            Label(error, systemImage: "xmark.octagon.fill")
                .foregroundStyle(.red)
                .lineLimit(3)
                .textSelection(.enabled)
        } else if model.isPreparing {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(model.mode == .files ? "Packing files and preparing the stream…" : "Preparing the test pattern…")
                    .foregroundStyle(.secondary)
            }
        } else if model.isRunning {
            Label("Transmitting on “\(model.selectedDisplay?.name ?? "display")”. Esc or click there to stop.",
                  systemImage: "dot.radiowaves.left.and.right")
                .lineLimit(2)
        } else if let lastStop = model.lastStop {
            Text(lastStop).foregroundStyle(.secondary)
        } else if model.prepared != nil {
            Text("Ready. Point the receiver at the screen, then press Start.")
                .foregroundStyle(.secondary)
        } else if model.mode == .files && model.items.isEmpty {
            Text("Add files or folders to begin.").foregroundStyle(.secondary)
        } else {
            Text("Press Prepare to pack the data for this display and profile.")
                .foregroundStyle(.secondary)
                .lineLimit(2)
        }
    }
}

/// Makes a button the window's default (Return) action when `active`.
private struct DefaultActionIf: ViewModifier {
    let active: Bool
    init(_ active: Bool) { self.active = active }

    func body(content: Content) -> some View {
        if active {
            content.keyboardShortcut(.defaultAction)
        } else {
            content
        }
    }
}

private struct ItemRow: View {
    let item: SourceItem
    let summary: Photon.ScanSummary?
    let locked: Bool
    let onRemove: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: item.url.path))
                .resizable()
                .frame(width: 24, height: 24)
            VStack(alignment: .leading, spacing: 1) {
                Text(item.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(item.location)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.head)
            }
            Spacer(minLength: 8)
            Text(detail)
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .lineLimit(1)
            Button(action: onRemove) {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .disabled(locked)
            .help("Remove from the selection")
            .accessibilityLabel("Remove \(item.name)")
        }
        .padding(.vertical, 5)
    }

    private var detail: String {
        guard let summary else { return "…" }
        if item.isDirectory {
            return "\(Fmt.count(summary.files, "file", "files")) · \(Fmt.bytes(summary.bytes))"
        }
        return Fmt.bytes(summary.bytes)
    }
}
