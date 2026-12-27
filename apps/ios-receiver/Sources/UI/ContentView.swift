import SwiftUI
import UIKit

struct ContentView: View {
    @Environment(ReceiverModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    /// Collapsed by default so the preview is free for aiming.
    @AppStorage("showDiagnostics") private var showDiagnostics = false
    @State private var showControls = false
    @State private var showFormats = false
    @State private var showHistory = false

    var body: some View {
        @Bindable var model = model
        ZStack {
            Color.black.ignoresSafeArea()
            background
            GeometryReader { proxy in
                hud(size: proxy.size)
            }
            .padding(8)
        }
        .preferredColorScheme(.dark)
        .statusBarHidden()
        .persistentSystemOverlays(.hidden)
        .task {
            await model.start()
        }
        .onChange(of: scenePhase) { _, phase in
            switch phase {
            case .active: model.sceneBecameActive()
            case .background: model.sceneEnteredBackground()
            default: break
            }
        }
        .fullScreenCover(isPresented: $model.showResults) {
            if let transfer = self.model.completed {
                ResultsView(transfer: transfer)
                    .environment(self.model)
                    .preferredColorScheme(.dark)
            }
        }
        .sheet(isPresented: $showFormats) {
            FormatsSheet()
                .environment(self.model)
                .preferredColorScheme(.dark)
        }
        .sheet(isPresented: $showHistory) {
            HistoryView()
                .preferredColorScheme(.dark)
        }
    }

    // MARK: Background: the live preview, when there is a camera

    @ViewBuilder private var background: some View {
        switch model.cameraState {
        case .unavailable, .denied:
            EmptyView()
        default:
            LivePreview()
                .ignoresSafeArea()
        }
    }

    /// Explains why there is no picture: no camera, no permission, an error
    /// or an interruption.
    @ViewBuilder private var cameraMessage: some View {
        switch model.cameraState {
        case .unavailable:
            CameraMessage(
                icon: "video.slash", title: "Camera unavailable",
                text: "This device has no back wide-angle camera (for example the iOS Simulator), so there is nothing to receive from. History and the debug tools still work.")
        case .denied:
            CameraMessage(
                icon: "lock.shield", title: "Camera access is off",
                text: "PhotonBridge reads the coded frames with the camera. Allow camera access in Settings to receive files.",
                actionTitle: "Open Settings"
            ) {
                if let url = URL(string: UIApplication.openSettingsURLString) {
                    UIApplication.shared.open(url)
                }
            }
        case .failed(let reason):
            CameraMessage(icon: "exclamationmark.triangle", title: "Camera error", text: reason)
        case .interrupted(let reason):
            CameraMessage(icon: "pause.circle", title: "Camera paused", text: reason)
        case .idle, .starting, .running:
            // Whenever the format request could not be met as asked, say so
            // where it is seen, not only inside the diagnostics panel.
            if let note = model.selectionNote {
                CameraMessage(icon: "info.circle", title: "Capture format", text: note)
            }
        }
    }

    // MARK: Floating panels

    @ViewBuilder private func hud(size: CGSize) -> some View {
        let portrait = size.height > size.width
        if portrait {
            VStack(spacing: 8) {
                StatusCard(isPortrait: true)
                cameraMessage
                if showDiagnostics {
                    DiagnosticsPanel()
                        .frame(maxHeight: size.height * 0.30)
                }
                Spacer(minLength: 0)
                debugBanner
                if showControls {
                    ControlsPanel()
                        .frame(maxHeight: size.height * 0.38)
                }
                toolbar
            }
        } else {
            let column = min(320, size.width * 0.38)
            HStack(alignment: .top, spacing: 8) {
                VStack(spacing: 8) {
                    StatusCard(isPortrait: false)
                    if showDiagnostics {
                        DiagnosticsPanel()
                    }
                    Spacer(minLength: 0)
                }
                .frame(width: column)
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: 8) {
                    toolbar
                    cameraMessage
                    if showControls {
                        ControlsPanel()
                    }
                    Spacer(minLength: 0)
                    debugBanner
                }
                .frame(width: column)
            }
        }
    }

    private var toolbar: some View {
        HStack(spacing: 10) {
            Spacer(minLength: 0)
            ToolbarToggle(title: "Camera controls", icon: "slider.horizontal.3", isOn: $showControls)
            ToolbarToggle(title: "Diagnostics", icon: "waveform.path.ecg", isOn: $showDiagnostics)
            ToolbarButton(title: "Formats", icon: "list.bullet.rectangle") { showFormats = true }
            ToolbarButton(title: "History", icon: "clock.arrow.circlepath") { showHistory = true }
            #if DEBUG
            DebugMenu()
            #endif
        }
    }

    @ViewBuilder private var debugBanner: some View {
        #if DEBUG
        if let message = model.debugMessage {
            Panel {
                HStack(alignment: .top) {
                    if model.debugBusy {
                        ProgressView()
                            .controlSize(.small)
                    }
                    Text(message)
                        .font(.caption2.monospaced())
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("debugMessage")
                    Button("Dismiss", systemImage: "xmark") {
                        model.debugMessage = nil
                    }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                    .disabled(model.debugBusy)
                }
            }
        }
        #endif
    }
}

/// The preview plus the finder outline. Kept in its own view so that the
/// per-frame updates do not re-evaluate the rest of the screen.
private struct LivePreview: View {
    @Environment(ReceiverModel.self) private var model

    var body: some View {
        CameraPreview(session: model.camera.session, overlay: overlay, configurationToken: model.activeFormat?.format.id ?? -1)
    }

    private var overlay: LockOverlay? {
        let frame = model.frame
        guard frame.locked, frame.corners.count == 4, !model.status.state.isFinal else { return nil }
        return LockOverlay(corners: frame.corners, decoding: frame.tilesOK > 0)
    }
}

private struct CameraMessage: View {
    let icon: String
    let title: String
    let text: String
    var actionTitle: String?
    var action: (() -> Void)?

    var body: some View {
        Panel {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: icon)
                    .font(.title2)
                    .foregroundStyle(.yellow)
                VStack(alignment: .leading, spacing: 6) {
                    Text(title)
                        .font(.headline)
                    Text(text)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if let actionTitle, let action {
                        Button(actionTitle, action: action)
                            .buttonStyle(.borderedProminent)
                            .controlSize(.small)
                    }
                }
                Spacer(minLength: 0)
            }
        }
        .accessibilityElement(children: .contain)
    }
}

private struct ToolbarToggle: View {
    let title: String
    let icon: String
    @Binding var isOn: Bool

    var body: some View {
        Button {
            withAnimation(.snappy(duration: 0.2)) {
                isOn.toggle()
            }
        } label: {
            Image(systemName: icon)
                .font(.body.weight(.medium))
                .frame(width: 44, height: 44)
                .foregroundStyle(isOn ? Color.black : Color.white)
                .background(isOn ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.ultraThinMaterial), in: Circle())
        }
        .accessibilityLabel(title)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

private struct ToolbarButton: View {
    let title: String
    let icon: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.body.weight(.medium))
                .frame(width: 44, height: 44)
                .foregroundStyle(.white)
                .background(.ultraThinMaterial, in: Circle())
        }
        .accessibilityLabel(title)
    }
}
