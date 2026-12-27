import AVFoundation
import Observation
import SwiftUI
import UIKit
import os

/// A finished, verified transfer as shown on the results screen.
struct CompletedTransfer: Identifiable, Sendable, Equatable {
    let id = UUID()
    let folder: URL
    let status: ReceiverStatus
    let message: String
    /// Produced by the debug loopback self-test, not by the camera.
    var isSynthetic = false
}

/// Main-actor state for the whole app. The capture controller and the engine
/// run on their own queues and report here through events.
@MainActor
@Observable
final class ReceiverModel {
    // Camera
    var cameraState: CameraState = .idle
    var formats: [FormatInfo] = []
    var activeFormat: ActiveFormat?
    var selectionNote: String?
    var capabilities = CameraCapabilities()
    var controls = CameraControls()
    var controlsNote: String?
    var live = CameraLive()
    private(set) var preferences = CapturePreferences()
    private(set) var autoTuneOnLock = true
    private(set) var equalize = true

    // Decoder
    var frame = FrameUpdate()
    var status = ReceiverStatus()
    var stats = CaptureStats()
    var completed: CompletedTransfer?
    /// Presentation of the results screen for `completed`.
    var showResults = false
    /// Message of a transfer that was reassembled but failed verification.
    var failureMessage: String?
    var decoderAvailable = true
    var thermalState: ProcessInfo.ThermalState = ProcessInfo.processInfo.thermalState

    // Diagnostic capture (available in release builds)
    var captureBusy = false
    var captureMessage: String?
    /// The most recent `.pbcap` written, for the share button.
    var lastCaptureURL: URL?

    // Debug tools
    var debugBusy = false
    var debugMessage: String?

    let coreVersion = PhotonDecoder.coreVersion

    @ObservationIgnored let engine: ReceiverEngine
    @ObservationIgnored let camera: CaptureController
    @ObservationIgnored private let log = Logger(subsystem: "dev.photonbridge.receiver", category: "model")
    @ObservationIgnored private var started = false
    /// True while the debug loopback (not the camera) feeds the decoder.
    @ObservationIgnored private var syntheticSource = false
    @ObservationIgnored private var isActive = true
    @ObservationIgnored private var thermalObserver: NSObjectProtocol?

    private enum Keys {
        static let targetFPS = "targetFPS"
        static let resolution = "resolutionLimit"
        static let autoTune = "autoTuneOnLock"
        static let equalize = "equalize"
    }

    init() {
        let defaults = UserDefaults.standard
        defaults.register(defaults: [
            Keys.targetFPS: CapturePreferences.defaultFrameRate, Keys.resolution: ResolutionLimit.uhd4K.rawValue, Keys.autoTune: true, Keys.equalize: true,
        ])
        let fps = defaults.integer(forKey: Keys.targetFPS)
        var storedPreferences = CapturePreferences()
        storedPreferences.targetFPS = CapturePreferences.frameRateOptions.contains(fps) ? fps : CapturePreferences.defaultFrameRate
        storedPreferences.resolutionLimit = ResolutionLimit(rawValue: defaults.integer(forKey: Keys.resolution)) ?? .uhd4K
        let storedEqualize = defaults.bool(forKey: Keys.equalize)

        let engine = ReceiverEngine(outputDirectory: TransferStore.outputDirectory, equalize: storedEqualize)
        self.engine = engine
        camera = CaptureController(engine: engine)
        preferences = storedPreferences
        autoTuneOnLock = defaults.bool(forKey: Keys.autoTune)
        equalize = storedEqualize
        decoderAvailable = engine.isDecoderAvailable

        engine.setEventHandler { [weak self] event in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(event) }
            }
        }
        camera.setEventHandler { [weak self] event in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(event) }
            }
        }
        thermalObserver = NotificationCenter.default.addObserver(forName: ProcessInfo.thermalStateDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.thermalState = ProcessInfo.processInfo.thermalState
            }
        }
    }

    // MARK: Lifecycle

    /// First launch of the camera: check the hardware, then the permission.
    func start() async {
        guard !started else { return }
        started = true
        #if DEBUG
        DebugTools.logLinkCheck()
        #endif
        await startCamera()
        #if DEBUG
        if let kind = UserDefaults.standard.string(forKey: "PBSelfTest") {
            runSelfTest(kind == "pattern" ? .testPattern : .files)
        }
        #endif
    }

    private func startCamera() async {
        guard CaptureController.hasCamera else {
            cameraState = .unavailable
            updateIdleTimer()
            return
        }
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            resumeCapture()
        case .notDetermined:
            if await AVCaptureDevice.requestAccess(for: .video) {
                resumeCapture()
            } else {
                cameraState = .denied
            }
        default:
            cameraState = .denied
        }
        updateIdleTimer()
    }

    private func resumeCapture() {
        guard isActive, completed == nil else { return }
        camera.start(preferences: preferences, autoTune: autoTuneOnLock)
    }

    func sceneBecameActive() {
        isActive = true
        guard started else { return }
        Task { await startCamera() }
    }

    func sceneEnteredBackground() {
        isActive = false
        camera.stop()
        updateIdleTimer()
    }

    /// The screen must not dim or lock while frames are being captured.
    private func updateIdleTimer() {
        let capturing: Bool
        switch cameraState {
        case .running, .starting: capturing = true
        default: capturing = false
        }
        UIApplication.shared.isIdleTimerDisabled = (capturing || debugBusy) && completed == nil && isActive
    }

    // MARK: Events

    private func handle(_ event: ReceiverEngine.Event) {
        switch event {
        case .frame(let update):
            frame = update
        case .status(let newStatus, let newStats):
            status = newStatus
            stats = newStats
        case .finished(let finalStatus, let outputDirectory, let message):
            status = finalStatus
            if finalStatus.state == .complete, !outputDirectory.isEmpty {
                completed = CompletedTransfer(
                    folder: URL(fileURLWithPath: outputDirectory, isDirectory: true), status: finalStatus, message: message,
                    isSynthetic: syntheticSource)
                showResults = true
                failureMessage = nil
                UINotificationFeedbackGenerator().notificationOccurred(.success)
                // Nothing left to decode: stop the sensor (heat, battery).
                camera.stop()
            } else {
                failureMessage = message.isEmpty ? "The transfer could not be verified." : message
                UINotificationFeedbackGenerator().notificationOccurred(.error)
            }
            log.info("finished: state \(finalStatus.state.rawValue) \(message, privacy: .public)")
            updateIdleTimer()
        }
    }

    private func handle(_ event: CaptureController.Event) {
        switch event {
        case .state(let state):
            cameraState = state
            updateIdleTimer()
        case .configured(let formats, let active, let capabilities, let note):
            self.formats = formats
            activeFormat = active
            self.capabilities = capabilities
            selectionNote = note
        case .controls(let newControls, let note):
            controls = newControls
            controlsNote = note
        case .live(let values):
            live = values
        }
    }

    // MARK: User actions

    func setTargetFPS(_ fps: Int) {
        guard fps != preferences.targetFPS else { return }
        preferences.targetFPS = fps
        UserDefaults.standard.set(fps, forKey: Keys.targetFPS)
        camera.setPreferences(preferences)
    }

    func setResolutionLimit(_ limit: ResolutionLimit) {
        guard limit != preferences.resolutionLimit else { return }
        preferences.resolutionLimit = limit
        UserDefaults.standard.set(limit.rawValue, forKey: Keys.resolution)
        camera.setPreferences(preferences)
    }

    func setAutoTuneOnLock(_ enabled: Bool) {
        autoTuneOnLock = enabled
        UserDefaults.standard.set(enabled, forKey: Keys.autoTune)
        camera.setAutoTune(enabled)
    }

    /// Recreates the decoder, so any transfer in flight starts over.
    func setEqualize(_ enabled: Bool) {
        guard enabled != equalize else { return }
        equalize = enabled
        UserDefaults.standard.set(enabled, forKey: Keys.equalize)
        let engine = engine
        DispatchQueue.global(qos: .userInitiated).async {
            engine.recreateDecoder(equalize: enabled)
        }
        failureMessage = nil
    }

    func send(_ command: ControlCommand) {
        camera.send(command)
    }

    func setISOFromSlider(_ iso: Float) {
        controls.iso = iso
        camera.send(.isoSlider(iso))
    }

    func setLensPositionFromSlider(_ position: Float) {
        controls.lensPosition = position
        controls.focus = .manual
        camera.send(.focusManual(position))
    }

    /// "Receive another" / "Try again": `pb_rx_reset`, then search again.
    func receiveAnother() {
        showResults = false
        completed = nil
        failureMessage = nil
        frame = FrameUpdate()
        status = ReceiverStatus()
        let engine = engine
        DispatchQueue.global(qos: .userInitiated).async {
            engine.reset()
        }
        camera.prepareForNextTransfer()
        Task { await startCamera() }
    }

    // MARK: Diagnostic capture

    /// Write the next 8 camera frames exactly as the decoder received them,
    /// with all camera and receiver state, to `Documents/Diagnostics`.
    /// `spread` keeps every 6th frame instead of 8 consecutive ones, so the
    /// capture spans several display frames.
    func saveDiagnosticCapture(spread: Bool) {
        guard !captureBusy else { return }
        guard CaptureController.hasCamera else {
            captureMessage = "No camera on this device: nothing to capture."
            return
        }
        captureBusy = true
        captureMessage = spread ? "Capturing 8 frames (every 6th)…" : "Capturing 8 frames…"
        let info = Bundle.main.infoDictionary ?? [:]
        var system = utsname()
        uname(&system)
        let machine = withUnsafeBytes(of: &system.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        #if DEBUG
        let configuration = "Debug"
        #else
        let configuration = "Release"
        #endif
        let extra: [String: Any] = [
            "app": "PhotonBridge \(info["CFBundleShortVersionString"] as? String ?? "?") (\(info["CFBundleVersion"] as? String ?? "?")) \(configuration)",
            "core": coreVersion,
            "device_model": machine,
            "os": "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)",
            "date": ISO8601DateFormatter().string(from: Date()),
            "equalize": equalize,
            "autoTuneOnLock": autoTuneOnLock,
            "thermalState": Format.thermal(thermalState).0,
            "cameraState": String(describing: cameraState),
            "interfaceOrientation": interfaceOrientationName,
            "spread": spread,
        ]
        camera.armDiagnosticCapture(frames: 8, every: spread ? 6 : 1, extra: JSONObject(extra)) { [weak self] result in
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.captureBusy = false
                    switch result {
                    case .success(let summary):
                        self.lastCaptureURL = summary.url
                        let size = Format.bytes(UInt64(max(summary.bytes, 0)))
                        if summary.frames == summary.requested {
                            self.captureMessage = "Saved \(summary.url.lastPathComponent) (\(size)) in Files > PhotonBridge > Diagnostics."
                        } else {
                            self.captureMessage = "Saved \(summary.url.lastPathComponent) (\(size)) with only \(summary.frames) of \(summary.requested) frames: the camera stopped delivering."
                        }
                    case .failure(let error):
                        self.captureMessage = "Capture failed: \(error.localizedDescription)"
                    }
                }
            }
        }
    }

    private var interfaceOrientationName: String {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        switch scene?.interfaceOrientation {
        case .portrait: return "portrait"
        case .portraitUpsideDown: return "portraitUpsideDown"
        case .landscapeLeft: return "landscapeLeft"
        case .landscapeRight: return "landscapeRight"
        default: return "unknown"
        }
    }

    // MARK: Debug tools

    #if DEBUG
    func runSelfTest(_ kind: LoopbackSelfTest.Kind) {
        guard !debugBusy else { return }
        debugBusy = true
        debugMessage = "Running loopback self-test…"
        syntheticSource = true
        showResults = false
        completed = nil
        failureMessage = nil
        updateIdleTimer()
        let engine = engine
        Task.detached(priority: .userInitiated) {
            engine.setCameraFeedEnabled(false)
            engine.reset()
            let report = LoopbackSelfTest.run(kind: kind, sink: engine)
            engine.setCameraFeedEnabled(true)
            DebugTools.log.notice("SELFTEST \(report.passed ? "PASS" : "FAIL", privacy: .public): \(report.summary, privacy: .public)")
            print("SELFTEST \(report.passed ? "PASS" : "FAIL"): \(report.summary)")
            // The engine's events hop through the main queue; let the final
            // one land before the synthetic flag is cleared.
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    self.debugBusy = false
                    self.syntheticSource = false
                    self.debugMessage = (report.passed ? "Self-test passed. " : "Self-test FAILED. ") + report.summary
                        + "\nSynthetic frames and timestamps: not a measurement of an optical link."
                    self.updateIdleTimer()
                }
            }
        }
    }

    /// Run still images (photos of a transmitting screen) through
    /// `pb_rx_push_bgra`, in order, as if they were consecutive frames.
    func decodeStillImages(_ images: [Data]) {
        guard !debugBusy, !images.isEmpty else { return }
        debugBusy = true
        debugMessage = "Decoding \(images.count) image(s)…"
        showResults = false
        completed = nil
        failureMessage = nil
        let engine = engine
        Task.detached(priority: .userInitiated) {
            engine.setCameraFeedEnabled(false)
            engine.reset()
            let summary = DebugTools.decode(images: images, sink: engine)
            engine.setCameraFeedEnabled(true)
            DebugTools.log.notice("still images: \(summary, privacy: .public)")
            await MainActor.run {
                self.debugBusy = false
                self.debugMessage = summary
            }
        }
    }
    #endif
}
