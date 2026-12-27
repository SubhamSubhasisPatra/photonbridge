import AVFoundation
import Foundation
import os

/// The AVFoundation side: one physical wide-angle camera, a run-time chosen
/// format, fixed frame rate, manual exposure / focus / white-balance control,
/// and a video data output whose 420f buffers go straight to the engine.
///
/// Focus is never frozen automatically: it stays on continuous autofocus
/// (restricted to the near range), because the user keeps moving towards the
/// screen after the first lock. Auto-tune only pins exposure and white
/// balance, only once tiles really decode, and undoes that as soon as
/// nothing decodes any more.
///
/// Threading: session and device configuration happen on `sessionQueue`;
/// sample buffers arrive on `captureQueue` and are decoded there,
/// synchronously, so late frames are discarded by AVFoundation instead of
/// queueing up. Nothing here touches the main thread.
final class CaptureController: NSObject, @unchecked Sendable {
    enum Event: Sendable {
        case state(CameraState)
        case configured(formats: [FormatInfo], active: ActiveFormat?, capabilities: CameraCapabilities, note: String?)
        case controls(CameraControls, note: String?)
        case live(CameraLive)
    }

    /// Read by the preview layer on the main thread; configured on `sessionQueue`.
    let session = AVCaptureSession()

    private let engine: ReceiverEngine
    private let log = Logger(subsystem: "dev.photonbridge.receiver", category: "capture")
    private let sessionQueue = DispatchQueue(label: "dev.photonbridge.receiver.session", qos: .userInitiated)
    private let captureQueue = DispatchQueue(label: "dev.photonbridge.receiver.capture", qos: .userInteractive)

    // sessionQueue-confined state
    private var onEvent: (@Sendable (Event) -> Void)?
    private var device: AVCaptureDevice?
    private let output = AVCaptureVideoDataOutput()
    private var isConfigured = false
    private var wantsRunning = false
    private var preferences = CapturePreferences()
    private var controls = CameraControls()
    private var activeFPS: Double = 30
    private var autoTuneEnabled = true
    private var liveTimer: DispatchSourceTimer?
    private var observers: [NSObjectProtocol] = []
    /// Reason of the interruption in progress, nil when there is none.
    private var interruption: String?
    /// How often auto-tune had to be undone because nothing decoded with the
    /// exposure pinned. After `maxAutoTuneReverts` it stays off for the transfer.
    private var autoTuneReverts = 0
    private static let maxAutoTuneReverts = 3
    /// Seconds a diagnostic capture waits for frames before it is written
    /// with what it has.
    private static let captureTimeout = 6.0

    /// The single physical main camera. Deliberately not a virtual
    /// multi-camera device: those switch lenses for close focus and refuse
    /// custom exposure and lens-position locks.
    static func mainCamera() -> AVCaptureDevice? {
        AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)
    }

    static var hasCamera: Bool { mainCamera() != nil }

    init(engine: ReceiverEngine) {
        self.engine = engine
        super.init()
        engine.setLockStableHandler { [weak self] in
            self?.lockBecameStable()
        }
        engine.setLockLostHandler { [weak self] reason in
            self?.lockWasLost(reason)
        }
    }

    deinit {
        for observer in observers {
            NotificationCenter.default.removeObserver(observer)
        }
        liveTimer?.cancel()
    }

    // MARK: Public API (any thread)

    func setEventHandler(_ handler: @escaping @Sendable (Event) -> Void) {
        sessionQueue.async { self.onEvent = handler }
    }

    func start(preferences: CapturePreferences, autoTune: Bool) {
        sessionQueue.async {
            self.preferences = preferences
            self.autoTuneEnabled = autoTune
            self.wantsRunning = true
            self.startLocked()
        }
    }

    func stop() {
        sessionQueue.async {
            self.wantsRunning = false
            self.stopLiveTimer()
            if self.session.isRunning {
                self.session.stopRunning()
            }
        }
    }

    /// Change the frame-rate target or the resolution limit.
    func setPreferences(_ preferences: CapturePreferences) {
        sessionQueue.async {
            guard preferences != self.preferences else { return }
            self.preferences = preferences
            guard self.isConfigured, let device = self.device else { return }
            let usable = self.applyFormat(to: device)
            self.reapplyControlsAfterFormatChange(device)
            self.publishConfiguration(device, note: self.lastSelectionNote)
            if !usable {
                self.emit(.state(.failed(self.lastSelectionNote ?? "The camera could not be configured.")))
            }
        }
    }

    func setAutoTune(_ enabled: Bool) {
        sessionQueue.async {
            self.autoTuneEnabled = enabled
            if enabled, !self.controls.setByAutoTune {
                self.autoTuneReverts = 0
                self.engine.armLockNotification()
            }
        }
    }

    /// Save the next `frames` delivered buffers (every `every`-th one) with
    /// the camera and receiver state to `Documents/Diagnostics`. `extra`
    /// holds what only the app knows (versions, device, preferences).
    func armDiagnosticCapture(frames: Int, every: Int, extra: JSONObject, completion: @escaping DiagnosticCapture.Completion) {
        sessionQueue.async {
            var head = extra.value
            head["camera"] = self.captureHeader()
            let capture = self.engine.armCapture(frames: frames, every: every, header: JSONObject(head), completion: completion)
            // A camera that delivers nothing is a finding too: write the
            // header and whatever arrived instead of waiting for ever.
            self.sessionQueue.asyncAfter(deadline: .now() + Self.captureTimeout) {
                capture.finishEarly()
            }
        }
    }

    func send(_ command: ControlCommand) {
        sessionQueue.async {
            guard let device = self.device else { return }
            self.execute(command, on: device)
        }
    }

    /// Called for "Receive another": if auto-tune pinned exposure and white
    /// balance, hand them back to the camera (the phone may have moved) and
    /// tune again once tiles decode. Hand-made settings are left alone.
    func prepareForNextTransfer() {
        sessionQueue.async {
            guard let device = self.device else { return }
            self.autoTuneReverts = 0
            if self.controls.setByAutoTune, self.returnExposureAndWhiteBalanceToAuto(device) {
                self.emit(.controls(self.controls, note: nil))
            }
            if self.autoTuneEnabled, self.controls.exposure == .auto, !self.controls.whiteBalanceLocked {
                self.engine.armLockNotification()
            }
        }
    }

    // MARK: Session set-up (sessionQueue)

    private func emit(_ event: Event) {
        onEvent?(event)
    }

    private func startLocked() {
        if !isConfigured {
            guard configureSession() else { return }
        }
        if !session.isRunning {
            emit(.state(.starting))
            session.startRunning()
        }
        if session.isRunning {
            emitRunningState()
        }
        startLiveTimer()
    }

    /// A session stays "running" while it is interrupted (another app has
    /// the camera, system pressure); say so instead of claiming frames flow.
    private func emitRunningState() {
        if session.isInterrupted {
            emit(.state(.interrupted(interruption ?? "The camera was interrupted.")))
        } else {
            interruption = nil
            emit(.state(.running))
        }
    }

    /// Ask the output for 420f when it offers it, else 420v: the only two
    /// layouts the decoder reads. False when it offers neither; nothing is
    /// assumed to be converted for us.
    private func selectOutputPixelFormat() -> Bool {
        let offered = output.availableVideoPixelFormatTypes
        let current = (output.videoSettings?[kCVPixelBufferPixelFormatTypeKey as String] as? NSNumber)?.uint32Value
        for candidate in [FormatInfo.fourCC420f, FormatInfo.fourCC420v] where offered.contains(candidate) {
            if current != candidate {
                output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: candidate]
            }
            return true
        }
        return false
    }

    private var noOutputFormatText: String {
        let offered = output.availableVideoPixelFormatTypes.map { fourCCString($0) }.joined(separator: ", ")
        return "The camera offers no 8-bit 4:2:0 video output (420f or 420v) in this format. Offered: \(offered.isEmpty ? "nothing" : offered)."
    }

    private func configureSession() -> Bool {
        guard let device = Self.mainCamera() else {
            emit(.state(.unavailable))
            return false
        }
        let input: AVCaptureDeviceInput
        do {
            input = try AVCaptureDeviceInput(device: device)
        } catch {
            emit(.state(.failed("Could not open the camera: \(error.localizedDescription)")))
            return false
        }

        session.beginConfiguration()
        // The device's activeFormat drives the session, not a preset.
        session.sessionPreset = .inputPriority
        // Keep the device in sRGB; a wide-colour switch would change the
        // colour response the decoder calibrates against.
        session.automaticallyConfiguresCaptureDeviceForWideColor = false
        guard session.canAddInput(input) else {
            session.commitConfiguration()
            emit(.state(.failed("The capture session refused the camera input.")))
            return false
        }
        session.addInput(input)

        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue: captureQueue)
        guard session.canAddOutput(output) else {
            session.removeInput(input)
            session.commitConfiguration()
            emit(.state(.failed("The capture session refused the video data output.")))
            return false
        }
        session.addOutput(output)
        // Only now does the output know what it can deliver.
        guard selectOutputPixelFormat() else {
            let text = noOutputFormatText
            session.removeOutput(output)
            session.removeInput(input)
            session.commitConfiguration()
            emit(.state(.failed(text)))
            return false
        }
        if let connection = output.connection(with: .video) {
            // Buffers are handed over unrotated and unmirrored; the decoder
            // tries all four rotations of the frame.
            if connection.isVideoRotationAngleSupported(0) {
                connection.videoRotationAngle = 0
            }
            if connection.isVideoStabilizationSupported {
                connection.preferredVideoStabilizationMode = .off
            }
            if connection.isVideoMirroringSupported {
                connection.automaticallyAdjustsVideoMirroring = false
                connection.isVideoMirrored = false
            }
        }
        session.commitConfiguration()

        self.device = device
        guard applyFormat(to: device) else {
            session.beginConfiguration()
            session.removeOutput(output)
            session.removeInput(input)
            session.commitConfiguration()
            self.device = nil
            emit(.state(.failed(lastSelectionNote ?? "The camera could not be configured.")))
            return false
        }
        applyInitialDeviceState(device)
        installObservers()
        isConfigured = true
        publishConfiguration(device, note: lastSelectionNote)
        emit(.controls(controls, note: nil))
        if autoTuneEnabled {
            engine.armLockNotification()
        }
        return true
    }

    private var lastSelectionNote: String?

    /// Enumerate the formats the device reports and activate the best match
    /// for the current preferences. False when the camera cannot deliver
    /// 8-bit 4:2:0 frames at all; `lastSelectionNote` then says why.
    @discardableResult
    private func applyFormat(to device: AVCaptureDevice) -> Bool {
        let formats = device.formats
        let infos = formats.enumerated().map { FormatInfo(index: $0.offset, format: $0.element) }
        guard let choice = FormatSelector.choose(from: infos, targetFPS: Double(preferences.targetFPS), limit: preferences.resolutionLimit) else {
            lastSelectionNote = "The camera reports no 8-bit 4:2:0 (420f or 420v) video format, so there is nothing the decoder can read."
            return false
        }
        let format = formats[choice.format.id]
        do {
            try device.lockForConfiguration()
            defer { device.unlockForConfiguration() }
            session.beginConfiguration()
            device.activeFormat = format
            session.commitConfiguration()

            // Auto frame rate lowers the rate in low light, and it must be
            // off before the frame durations can be pinned.
            if #available(iOS 18.0, *), format.isAutoVideoFrameRateSupported {
                device.isAutoVideoFrameRateEnabled = false
            }
            let range = format.videoSupportedFrameRateRanges.first { $0.minFrameRate - 0.01 <= choice.fps && choice.fps <= $0.maxFrameRate + 0.01 }
            let duration: CMTime
            if let range, abs(range.maxFrameRate - choice.fps) < 0.01 {
                duration = range.minFrameDuration
            } else {
                duration = CMTime(value: 1, timescale: CMTimeScale(choice.fps.rounded()))
            }
            device.activeVideoMinFrameDuration = duration
            device.activeVideoMaxFrameDuration = duration
            activeFPS = choice.fps

            device.automaticallyAdjustsVideoHDREnabled = false
            if format.isVideoHDRSupported {
                device.isVideoHDREnabled = false
            }
            if device.isLowLightBoostSupported {
                device.automaticallyEnablesLowLightBoostWhenAvailable = false
            }
            if format.supportedColorSpaces.contains(.sRGB) {
                device.activeColorSpace = .sRGB
            }
            if device.isGeometricDistortionCorrectionSupported {
                device.isGeometricDistortionCorrectionEnabled = controls.geometricDistortionCorrection
            }
            lastSelectionNote = choice.note
        } catch {
            lastSelectionNote = "Could not configure the camera: \(error.localizedDescription)"
        }
        if let connection = output.connection(with: .video), connection.isVideoStabilizationSupported {
            connection.preferredVideoStabilizationMode = .off
        }
        // What the output offers can depend on the active format.
        guard selectOutputPixelFormat() else {
            lastSelectionNote = noOutputFormatText
            return false
        }
        return true
    }

    /// Requires the device configuration lock. Continuous autofocus, limited
    /// to the near range (a screen at arm's length), without the slow
    /// "smooth" ramp meant for recording.
    private func applyContinuousAutoFocus(_ device: AVCaptureDevice) {
        if device.isFocusModeSupported(.continuousAutoFocus) {
            device.focusMode = .continuousAutoFocus
        }
        if device.isAutoFocusRangeRestrictionSupported {
            device.autoFocusRangeRestriction = .near
        }
        if device.isSmoothAutoFocusSupported {
            device.isSmoothAutoFocusEnabled = false
        }
    }

    /// Requires the device configuration lock. Automatic exposure with a
    /// negative bias: metering averages a bright screen with a dark room and
    /// would clip the white level the decoder calibrates against.
    private func applyAutoExposure(_ device: AVCaptureDevice) {
        if device.isExposureModeSupported(.continuousAutoExposure) {
            device.exposureMode = .continuousAutoExposure
        }
        // An out-of-range bias raises an Objective-C exception.
        let low = device.minExposureTargetBias, high = device.maxExposureTargetBias
        if low.isFinite, high.isFinite, low <= high {
            device.setExposureTargetBias(min(max(CameraControls.autoExposureBias, low), high), completionHandler: nil)
        }
    }

    private func applyInitialDeviceState(_ device: AVCaptureDevice) {
        do {
            try device.lockForConfiguration()
            defer { device.unlockForConfiguration() }
            applyContinuousAutoFocus(device)
            applyAutoExposure(device)
            if device.isWhiteBalanceModeSupported(.continuousAutoWhiteBalance) {
                device.whiteBalanceMode = .continuousAutoWhiteBalance
            }
        } catch {
            log.error("initial device state: \(error.localizedDescription, privacy: .public)")
        }
        controls.exposure = .auto
        controls.focus = .continuous
        controls.whiteBalanceLocked = false
        controls.setByAutoTune = false
    }

    /// A new active format resets exposure limits; put manual settings back
    /// (clamped to the new limits).
    private func reapplyControlsAfterFormatChange(_ device: AVCaptureDevice) {
        if controls.exposure == .manual {
            let tuned = controls.setByAutoTune
            execute(.exposureManual(shutterSeconds: controls.shutterSeconds, iso: controls.iso), on: device)
            controls.setByAutoTune = tuned
        }
    }

    private func capabilities(of device: AVCaptureDevice) -> CameraCapabilities {
        let format = device.activeFormat
        let minFocus = device.minimumFocusDistance
        return CameraCapabilities(
            minISO: format.minISO, maxISO: format.maxISO,
            minExposureSeconds: format.minExposureDuration.seconds, maxExposureSeconds: format.maxExposureDuration.seconds,
            supportsCustomExposure: device.isExposureModeSupported(.custom),
            supportsContinuousAutoFocus: device.isFocusModeSupported(.continuousAutoFocus),
            supportsLensPosition: device.isLockingFocusWithCustomLensPositionSupported,
            supportsFocusLock: device.isFocusModeSupported(.locked),
            supportsWhiteBalanceLock: device.isWhiteBalanceModeSupported(.locked),
            supportsGeometricDistortionCorrection: device.isGeometricDistortionCorrectionSupported,
            minimumFocusDistanceMM: minFocus > 0 ? minFocus : nil)
    }

    private func publishConfiguration(_ device: AVCaptureDevice, note: String?) {
        let formats = device.formats
        let infos = formats.enumerated().map { FormatInfo(index: $0.offset, format: $0.element) }
        var active: ActiveFormat?
        if let index = formats.firstIndex(of: device.activeFormat) {
            let connection = output.connection(with: .video)
            var autoRate = false
            if #available(iOS 18.0, *) {
                autoRate = device.isAutoVideoFrameRateEnabled
            }
            let outputFormat = (output.videoSettings?[kCVPixelBufferPixelFormatTypeKey as String] as? NSNumber)?.uint32Value
            active = ActiveFormat(
                format: infos[index], fps: activeFPS, targetFPS: Double(preferences.targetFPS),
                videoHDREnabled: device.isVideoHDREnabled, autoFrameRateEnabled: autoRate,
                geometricDistortionCorrectionEnabled: device.isGeometricDistortionCorrectionSupported && device.isGeometricDistortionCorrectionEnabled,
                colorSpace: Self.name(of: device.activeColorSpace),
                outputPixelFormat: outputFormat.map(fourCCString) ?? "?",
                stabilization: Self.name(of: connection?.activeVideoStabilizationMode ?? .off))
        }
        emit(.configured(formats: infos, active: active, capabilities: capabilities(of: device), note: note))
    }

    private static func name(of space: AVCaptureColorSpace) -> String {
        switch space {
        case .sRGB: "sRGB"
        case .P3_D65: "P3 D65"
        case .HLG_BT2020: "HLG BT.2020"
        case .appleLog: "Apple Log"
        default: "colour space \(space.rawValue)"
        }
    }

    private static func name(of mode: AVCaptureVideoStabilizationMode) -> String {
        switch mode {
        case .off: "off"
        case .standard: "standard"
        case .cinematic: "cinematic"
        case .cinematicExtended: "cinematic extended"
        case .auto: "auto"
        default: "mode \(mode.rawValue)"
        }
    }

    // MARK: Manual control (sessionQueue)

    private func execute(_ command: ControlCommand, on device: AVCaptureDevice) {
        var note: String?
        var echo = true
        do {
            try device.lockForConfiguration()
            defer { device.unlockForConfiguration() }
            let format = device.activeFormat
            switch command {
            case .exposureAuto:
                applyAutoExposure(device)
                controls.exposure = .auto
                controls.setByAutoTune = false

            case .exposureManual(let shutterSeconds, let requestedISO):
                guard device.isExposureModeSupported(.custom) else {
                    note = "This camera does not support custom exposure."
                    break
                }
                let shutter = min(max(shutterSeconds, format.minExposureDuration.seconds), format.maxExposureDuration.seconds)
                var iso = requestedISO ?? device.iso * Float(device.exposureDuration.seconds / shutter)
                if iso.isNaN || iso <= 0 {
                    iso = format.minISO
                }
                let clamped = min(max(iso, format.minISO), format.maxISO)
                if requestedISO == nil, clamped != iso {
                    note = String(format: "Matching the brightness needs ISO %.0f; the format allows %.0f–%.0f.", iso, format.minISO, format.maxISO)
                }
                device.setExposureModeCustom(duration: Self.exposureTime(shutter, for: format), iso: clamped, completionHandler: nil)
                controls.exposure = .manual
                controls.shutterSeconds = shutter
                controls.iso = clamped
                controls.setByAutoTune = false

            case .isoSlider(let iso):
                echo = false
                guard device.isExposureModeSupported(.custom), controls.exposure == .manual else { break }
                let clamped = min(max(iso, format.minISO), format.maxISO)
                device.setExposureModeCustom(duration: AVCaptureDevice.currentExposureDuration, iso: clamped, completionHandler: nil)
                controls.iso = clamped
                controls.setByAutoTune = false

            case .focusContinuous:
                applyContinuousAutoFocus(device)
                controls.focus = .continuous
                controls.setByAutoTune = false

            case .focusLockCurrent:
                lockFocusAtCurrentPosition(device)
                controls.focus = .locked
                controls.lensPosition = device.lensPosition
                controls.setByAutoTune = false

            case .focusManual(let position):
                echo = controls.focus != .manual
                guard device.isLockingFocusWithCustomLensPositionSupported else {
                    note = "This camera does not support manual lens positions."
                    echo = true
                    break
                }
                let clamped = min(max(position, 0), 1)
                device.setFocusModeLocked(lensPosition: clamped, completionHandler: nil)
                controls.focus = .manual
                controls.lensPosition = clamped
                controls.setByAutoTune = false

            case .whiteBalanceAuto:
                if device.isWhiteBalanceModeSupported(.continuousAutoWhiteBalance) {
                    device.whiteBalanceMode = .continuousAutoWhiteBalance
                }
                controls.whiteBalanceLocked = false
                controls.setByAutoTune = false

            case .whiteBalanceLock:
                lockWhiteBalanceAtCurrentGains(device)
                controls.whiteBalanceLocked = true
                controls.setByAutoTune = false

            case .geometricDistortionCorrection(let enabled):
                if device.isGeometricDistortionCorrectionSupported {
                    device.isGeometricDistortionCorrectionEnabled = enabled
                    controls.geometricDistortionCorrection = device.isGeometricDistortionCorrectionEnabled
                } else {
                    note = "Geometric distortion correction is not available on this camera."
                }

            case .allAuto:
                applyAutoExposure(device)
                applyContinuousAutoFocus(device)
                autoTuneReverts = 0
                if device.isWhiteBalanceModeSupported(.continuousAutoWhiteBalance) {
                    device.whiteBalanceMode = .continuousAutoWhiteBalance
                }
                controls.exposure = .auto
                controls.focus = .continuous
                controls.whiteBalanceLocked = false
                controls.setByAutoTune = false
                if autoTuneEnabled {
                    engine.armLockNotification()
                }
            }
        } catch {
            note = "Camera busy: \(error.localizedDescription)"
        }
        // Handing exposure or white balance back by hand makes auto-tune
        // eligible again.
        switch command {
        case .exposureAuto, .whiteBalanceAuto:
            if autoTuneEnabled, controls.exposure == .auto, !controls.whiteBalanceLocked {
                autoTuneReverts = 0
                engine.armLockNotification()
            }
        default:
            break
        }
        if case .geometricDistortionCorrection = command {
            publishConfiguration(device, note: lastSelectionNote)
        }
        if echo || note != nil {
            emit(.controls(controls, note: note))
        }
    }

    /// A shutter time that is guaranteed to lie inside the format's limits
    /// (an out-of-range duration raises an Objective-C exception).
    private static func exposureTime(_ seconds: Double, for format: AVCaptureDevice.Format) -> CMTime {
        let requested = CMTime(seconds: seconds, preferredTimescale: 1_000_000_000)
        return CMTimeMaximum(format.minExposureDuration, CMTimeMinimum(requested, format.maxExposureDuration))
    }

    /// Requires the device configuration lock.
    private func lockFocusAtCurrentPosition(_ device: AVCaptureDevice) {
        if device.isLockingFocusWithCustomLensPositionSupported {
            device.setFocusModeLocked(lensPosition: AVCaptureDevice.currentLensPosition, completionHandler: nil)
        } else if device.isFocusModeSupported(.locked) {
            device.focusMode = .locked
        }
    }

    /// Requires the device configuration lock.
    private func lockWhiteBalanceAtCurrentGains(_ device: AVCaptureDevice) {
        if device.isLockingWhiteBalanceWithCustomDeviceGainsSupported {
            device.setWhiteBalanceModeLocked(with: AVCaptureDevice.currentWhiteBalanceGains, completionHandler: nil)
        } else if device.isWhiteBalanceModeSupported(.locked) {
            device.whiteBalanceMode = .locked
        }
    }

    // MARK: Auto-tune on lock

    /// Engine callback (capture queue): at least half the tiles have been
    /// decoding for about a second.
    private func lockBecameStable() {
        sessionQueue.async {
            guard self.autoTuneEnabled, self.autoTuneReverts < Self.maxAutoTuneReverts, let device = self.device else { return }
            self.autoTune(device, attempt: 0)
        }
    }

    /// Engine callback (capture queue): after an auto-tune, not one tile has
    /// decoded for a while, with or without the frame still being found. The
    /// pinned exposure probably no longer fits, so hand it back to the camera
    /// and tune again once tiles decode. Settings made by hand are never touched.
    private func lockWasLost(_ reason: ReceiverEngine.LockLossReason) {
        sessionQueue.async {
            guard self.autoTuneEnabled, self.controls.setByAutoTune, let device = self.device else { return }
            guard self.returnExposureAndWhiteBalanceToAuto(device) else { return }
            var again = true
            let note: String
            switch reason {
            case .noLock:
                note = "Lock lost: exposure and white balance back on auto, will tune again when tiles decode."
            case .nothingDecodes:
                self.autoTuneReverts += 1
                if self.autoTuneReverts >= Self.maxAutoTuneReverts {
                    again = false
                    note = "Nothing decoded with the exposure pinned, \(self.autoTuneReverts) times: exposure and white balance stay automatic for this transfer."
                } else {
                    note = "Nothing decoded with the exposure pinned: exposure and white balance back on auto, will tune again when tiles decode."
                }
            }
            if again {
                self.engine.armLockNotification()
            }
            self.emit(.controls(self.controls, note: note))
        }
    }

    /// Undo what auto-tune pinned. Focus is not touched (auto-tune never
    /// changes it). False when the device could not be locked.
    private func returnExposureAndWhiteBalanceToAuto(_ device: AVCaptureDevice) -> Bool {
        do {
            try device.lockForConfiguration()
            defer { device.unlockForConfiguration() }
            applyAutoExposure(device)
            if device.isWhiteBalanceModeSupported(.continuousAutoWhiteBalance) {
                device.whiteBalanceMode = .continuousAutoWhiteBalance
            }
        } catch {
            log.error("auto-tune revert: \(error.localizedDescription, privacy: .public)")
            return false
        }
        controls.exposure = .auto
        controls.whiteBalanceLocked = false
        controls.setByAutoTune = false
        return true
    }

    /// Pin what auto mode converged on while tiles decode: white balance at
    /// its current gains and exposure at a fixed shutter with the ISO scaled
    /// so the image brightness is preserved. Focus stays on continuous
    /// autofocus: the phone is hand-held and depth of field at this distance
    /// is about a centimetre.
    private func autoTune(_ device: AVCaptureDevice, attempt: Int) {
        // Only take over from automatic exposure and white balance; never
        // overwrite something the user set by hand.
        guard autoTuneEnabled, controls.exposure == .auto, !controls.whiteBalanceLocked else { return }
        if device.isAdjustingExposure && attempt < 10 {
            sessionQueue.asyncAfter(deadline: .now() + 0.2) {
                guard let device = self.device else { return }
                self.autoTune(device, attempt: attempt + 1)
            }
            return
        }
        var note: String?
        do {
            try device.lockForConfiguration()
            defer { device.unlockForConfiguration() }
            let format = device.activeFormat
            lockWhiteBalanceAtCurrentGains(device)
            controls.whiteBalanceLocked = true

            if device.isExposureModeSupported(.custom) {
                let currentShutter = device.exposureDuration.seconds
                let currentISO = device.iso
                let exposure = currentShutter * Double(currentISO) // brightness to preserve
                let minShutter = format.minExposureDuration.seconds
                let maxShutter = min(format.maxExposureDuration.seconds, 1.0 / max(activeFPS, 1))
                let wanted = CameraControls.autoTuneShutterSeconds
                var shutter = min(max(wanted, minShutter), maxShutter)
                var iso = Float(exposure / shutter)
                if iso > format.maxISO {
                    // Not enough gain for the short shutter: lengthen it just
                    // enough to keep the brightness.
                    iso = format.maxISO
                    shutter = min(max(exposure / Double(iso), minShutter), maxShutter)
                    note = String(format: "Auto-tune: the screen is too dim for 1/%.0f s at ISO %.0f; using 1/%.0f s.", 1 / wanted, iso, 1 / shutter)
                } else if iso < format.minISO {
                    // Very bright screen: keep minimum ISO and shorten the shutter.
                    iso = format.minISO
                    shutter = min(max(exposure / Double(iso), minShutter), maxShutter)
                    note = String(format: "Auto-tune: minimum ISO %.0f reached; using 1/%.0f s.", iso, 1 / shutter)
                }
                if iso.isFinite, iso > 0, shutter.isFinite, shutter > 0 {
                    let clamped = min(max(iso, format.minISO), format.maxISO)
                    device.setExposureModeCustom(duration: Self.exposureTime(shutter, for: format), iso: clamped, completionHandler: nil)
                    controls.exposure = .manual
                    controls.shutterSeconds = shutter
                    controls.iso = clamped
                }
            } else {
                note = "Auto-tune: custom exposure is not supported; exposure left on auto, white balance locked."
            }
            controls.setByAutoTune = true
        } catch {
            note = "Auto-tune could not lock the camera: \(error.localizedDescription)"
        }
        if note == nil {
            note = String(format: "Auto-tuned: white balance locked, shutter 1/%.0f s, ISO %.0f. Focus stays automatic.", 1 / controls.shutterSeconds, controls.iso)
        }
        emit(.controls(controls, note: note))
    }

    // MARK: Diagnostic capture (sessionQueue)

    /// Everything the camera side knows, for the header of a diagnostic capture.
    private func captureHeader() -> [String: Any] {
        var head: [String: Any] = [
            "session": ["configured": isConfigured, "running": session.isRunning, "interrupted": session.isInterrupted, "wantsRunning": wantsRunning],
            "preferences": ["targetFPS": preferences.targetFPS, "resolutionLimit": preferences.resolutionLimit.title],
            "controls": [
                "exposure": controls.exposure.rawValue, "shutter_s": controls.shutterSeconds, "iso": controls.iso,
                "focus": controls.focus.rawValue, "lensPosition": controls.lensPosition, "whiteBalanceLocked": controls.whiteBalanceLocked,
                "geometricDistortionCorrection": controls.geometricDistortionCorrection, "setByAutoTune": controls.setByAutoTune,
            ] as [String: Any],
            "autoTune": ["enabled": autoTuneEnabled, "reverts": autoTuneReverts],
            "selectionNote": lastSelectionNote ?? "",
            "activeFPS": activeFPS,
        ]
        let requested = (output.videoSettings?[kCVPixelBufferPixelFormatTypeKey as String] as? NSNumber)?.uint32Value
        var out: [String: Any] = [
            "requested": requested.map { fourCCString($0) } ?? "?",
            "available": output.availableVideoPixelFormatTypes.map { fourCCString($0) },
            "discardsLateFrames": output.alwaysDiscardsLateVideoFrames,
        ]
        if let connection = output.connection(with: .video) {
            out["rotationAngle"] = Double(connection.videoRotationAngle)
            out["mirrored"] = connection.isVideoMirrored
            out["stabilization"] = Self.name(of: connection.activeVideoStabilizationMode)
            out["active"] = connection.isActive
            out["enabled"] = connection.isEnabled
        }
        head["output"] = out
        guard let device else { return head }

        let format = device.activeFormat
        let formats = device.formats
        head["device"] = ["name": device.localizedName, "model": device.modelID, "type": device.deviceType.rawValue]
        head["activeFormat"] = String(describing: format)
        if let index = formats.firstIndex(of: format) {
            head["format"] = FormatInfo(index: index, format: format).reportLine
        }
        head["formats"] = formats.enumerated().map { FormatInfo(index: $0.offset, format: $0.element).reportLine }
        var autoRate = false
        if #available(iOS 18.0, *) {
            autoRate = device.isAutoVideoFrameRateEnabled
        }
        head["frameDuration"] = [
            "min_s": device.activeVideoMinFrameDuration.seconds, "max_s": device.activeVideoMaxFrameDuration.seconds, "autoFrameRate": autoRate,
        ] as [String: Any]
        head["colorSpace"] = Self.name(of: device.activeColorSpace)
        head["videoHDR"] = device.isVideoHDREnabled
        head["geometricDistortionCorrection"] = device.isGeometricDistortionCorrectionSupported && device.isGeometricDistortionCorrectionEnabled
        let gains = device.deviceWhiteBalanceGains
        head["exposure"] = [
            "mode": device.exposureMode.rawValue, "duration_s": device.exposureDuration.seconds, "iso": device.iso,
            "targetBias": device.exposureTargetBias, "targetOffset": device.exposureTargetOffset, "adjusting": device.isAdjustingExposure,
        ] as [String: Any]
        head["focus"] = [
            "mode": device.focusMode.rawValue, "lensPosition": device.lensPosition, "adjusting": device.isAdjustingFocus,
            "rangeRestriction": device.autoFocusRangeRestriction.rawValue, "smooth": device.isSmoothAutoFocusEnabled,
            "minimumFocusDistance_mm": device.minimumFocusDistance,
        ] as [String: Any]
        head["whiteBalance"] = [
            "mode": device.whiteBalanceMode.rawValue, "gains": [gains.redGain, gains.greenGain, gains.blueGain], "adjusting": device.isAdjustingWhiteBalance,
        ] as [String: Any]
        let caps = capabilities(of: device)
        head["capabilities"] = [
            "minISO": caps.minISO, "maxISO": caps.maxISO, "minExposure_s": caps.minExposureSeconds, "maxExposure_s": caps.maxExposureSeconds,
            "customExposure": caps.supportsCustomExposure, "continuousAutoFocus": caps.supportsContinuousAutoFocus,
            "lensPosition": caps.supportsLensPosition, "focusLock": caps.supportsFocusLock, "whiteBalanceLock": caps.supportsWhiteBalanceLock,
            "nearFocusRestriction": device.isAutoFocusRangeRestrictionSupported,
            "minExposureBias": device.minExposureTargetBias, "maxExposureBias": device.maxExposureTargetBias,
        ] as [String: Any]
        return head
    }

    /// Capture queue. Camera state for one frame of a diagnostic capture; the
    /// device is taken from the connection so no session-queue state is read.
    fileprivate static func frameMeta(sampleBuffer: CMSampleBuffer, pixelBuffer: CVPixelBuffer, connection: AVCaptureConnection) -> FrameMeta {
        var meta = FrameMeta()
        if let device = (connection.inputPorts.first?.input as? AVCaptureDeviceInput)?.device {
            let gains = device.deviceWhiteBalanceGains
            meta.exposureSeconds = device.exposureDuration.seconds
            meta.iso = device.iso
            meta.lensPosition = device.lensPosition
            meta.whiteBalanceGains = [gains.redGain, gains.greenGain, gains.blueGain]
            meta.adjustingFocus = device.isAdjustingFocus
            meta.adjustingExposure = device.isAdjustingExposure
            meta.adjustingWhiteBalance = device.isAdjustingWhiteBalance
            meta.exposureTargetOffset = device.exposureTargetOffset
        }
        if let exif = CMGetAttachment(sampleBuffer, key: "{Exif}" as CFString, attachmentModeOut: nil) as? NSDictionary,
           let cleaned = JSONObject.clean(exif) as? [String: Any] {
            meta.exif = JSONObject(cleaned)
        }
        meta.yCbCrMatrix = CVBufferCopyAttachment(pixelBuffer, kCVImageBufferYCbCrMatrixKey, nil) as? String
        return meta
    }

    // MARK: Live read-out and notifications (sessionQueue)

    private func startLiveTimer() {
        guard liveTimer == nil else { return }
        let timer = DispatchSource.makeTimerSource(queue: sessionQueue)
        timer.schedule(deadline: .now() + 0.25, repeating: 0.25)
        timer.setEventHandler { [weak self] in
            guard let self, let device = self.device else { return }
            self.emit(.live(CameraLive(
                iso: device.iso, exposureSeconds: device.exposureDuration.seconds, lensPosition: device.lensPosition,
                isAdjustingFocus: device.isAdjustingFocus, isAdjustingExposure: device.isAdjustingExposure,
                isAdjustingWhiteBalance: device.isAdjustingWhiteBalance)))
        }
        timer.resume()
        liveTimer = timer
    }

    private func stopLiveTimer() {
        liveTimer?.cancel()
        liveTimer = nil
    }

    private func installObservers() {
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: AVCaptureSession.runtimeErrorNotification, object: session, queue: nil) { [weak self] note in
            guard let self else { return }
            let error = note.userInfo?[AVCaptureSessionErrorKey] as? AVError
            let text = error?.localizedDescription ?? "unknown capture error"
            let wasReset = error?.code == .mediaServicesWereReset
            self.sessionQueue.async {
                if wasReset, self.wantsRunning {
                    self.session.startRunning()
                    if self.session.isRunning {
                        self.emitRunningState()
                    } else {
                        self.emit(.state(.failed(text)))
                    }
                } else {
                    self.emit(.state(.failed(text)))
                }
            }
        })
        observers.append(center.addObserver(forName: AVCaptureSession.wasInterruptedNotification, object: session, queue: nil) { [weak self] note in
            guard let self else { return }
            let reason = Self.interruptionText(note)
            self.sessionQueue.async {
                self.interruption = reason
                self.emit(.state(.interrupted(reason)))
            }
        })
        observers.append(center.addObserver(forName: AVCaptureSession.interruptionEndedNotification, object: session, queue: nil) { [weak self] _ in
            guard let self else { return }
            self.sessionQueue.async {
                self.interruption = nil
                guard self.session.isRunning else { return }
                self.emitRunningState()
            }
        })
    }

    private static func interruptionText(_ note: Notification) -> String {
        guard let raw = note.userInfo?[AVCaptureSessionInterruptionReasonKey] as? Int,
              let reason = AVCaptureSession.InterruptionReason(rawValue: raw)
        else { return "The camera was interrupted." }
        switch reason {
        case .videoDeviceNotAvailableInBackground: return "The camera is not available in the background."
        case .videoDeviceInUseByAnotherClient: return "Another app is using the camera."
        case .videoDeviceNotAvailableWithMultipleForegroundApps: return "The camera is not available with several apps on screen."
        case .videoDeviceNotAvailableDueToSystemPressure: return "The camera was shut down because the phone is too hot or under pressure."
        default: return "The camera was interrupted."
        }
    }
}

// MARK: - Sample buffers (captureQueue)

extension CaptureController: AVCaptureVideoDataOutputSampleBufferDelegate {
    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let timestamp = CMSampleBufferGetPresentationTimeStamp(sampleBuffer).seconds
        // Per-frame camera state is only read while a diagnostic capture wants it.
        let meta = engine.isCaptureArmed ? Self.frameMeta(sampleBuffer: sampleBuffer, pixelBuffer: pixelBuffer, connection: connection) : nil
        engine.process(pixelBuffer: pixelBuffer, timestamp: timestamp, meta: meta)
    }

    func captureOutput(_ output: AVCaptureOutput, didDrop sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        var reason = "unknown"
        if let attachment = CMGetAttachment(sampleBuffer, key: kCMSampleBufferAttachmentKey_DroppedFrameReason, attachmentModeOut: nil) {
            let value = attachment as? String ?? ""
            if value == (kCMSampleBufferDroppedFrameReason_FrameWasLate as String) {
                reason = "late (decoder busy)"
            } else if value == (kCMSampleBufferDroppedFrameReason_OutOfBuffers as String) {
                reason = "out of buffers"
            } else if value == (kCMSampleBufferDroppedFrameReason_Discontinuity as String) {
                reason = "discontinuity"
            } else if !value.isEmpty {
                reason = value
            }
        }
        engine.noteDroppedFrame(reason: reason)
    }
}
