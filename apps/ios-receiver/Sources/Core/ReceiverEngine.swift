import CoreVideo
import Foundation

/// Owns the decoder and everything that happens per frame: pushing the
/// buffer, timing it, throttling UI updates, noticing a stable lock, and
/// stopping once the decoder reports a final state.
///
/// `process(pixelBuffer:)` runs on the capture queue. Everything mutable is
/// guarded by `lock`, which is also what serialises the camera against the
/// debug still-image / self-test paths.
final class ReceiverEngine: @unchecked Sendable, FrameSink {
    enum Event: Sendable {
        case frame(FrameUpdate)
        case status(ReceiverStatus, CaptureStats)
        /// The decoder reached `complete` (verified) or `failed`.
        case finished(ReceiverStatus, outputDirectory: String, message: String)
    }

    let outputDirectory: URL

    private let lock = NSLock()
    private var decoder: PhotonDecoder?
    private var onEvent: (@Sendable (Event) -> Void)?
    private var onLockStable: (@Sendable () -> Void)?
    private var onLockLost: (@Sendable (LockLossReason) -> Void)?

    private var halted = false
    private var cameraFeedEnabled = true
    private var lockArmed = false
    /// Start of the current run of frames in which tiles decode, and the
    /// last such frame.
    private var decodingSince: Double?
    private var lastDecodingFrame: Double?
    private var lostArmed = false
    /// Start of the current run of frames from which nothing was decoded.
    private var uselessSince: Double?
    /// Start of the current run of "tiles decode but still searching" frames.
    private var ignoredSince: Double?
    private var lastIgnoredFrame: Double?

    private let captureLock = NSLock()
    private var capture: DiagnosticCapture?
    private var lastEmitted = FrameUpdate()
    private var lastFrameEmit: UInt64 = 0
    private var lastStatusEmit: UInt64 = 0

    private var stats = CaptureStats()
    private var windowStart: UInt64 = 0
    private var windowDelivered = 0
    private var windowDecoded = 0
    private var windowMsSum = 0.0
    private var windowMsMax = 0.0
    private var testSamples: [(time: Double, bytes: UInt64)] = []

    /// Why `onLockLost` fired.
    enum LockLossReason: Sendable {
        /// The frame is still found but no tile decodes any more.
        case nothingDecodes
        /// The frame is not found at all.
        case noLock
    }

    /// Seconds of data actually decoding (at least half the tiles of a
    /// frame) before `onLockStable` fires. A geometric lock alone is not
    /// enough: the finders lock from much further away than cells decode.
    static let stableLockSeconds = 1.0
    /// Frames between two display frames mix both and decode little; gaps up
    /// to this long do not restart the `stableLockSeconds` run.
    static let decodingGapSeconds = 0.25
    /// Seconds without a single decoded tile, after a stable lock, before
    /// `onLockLost` fires.
    static let lostLockSeconds = 1.5
    /// Seconds of "tiles decode, state stays searching" before the UI is told
    /// the transfer on screen was already received.
    static let alreadyReceivedSeconds = 2.0
    private static let frameEmitInterval: UInt64 = 33_000_000
    private static let statusEmitInterval: UInt64 = 200_000_000

    init(outputDirectory: URL, equalize: Bool) {
        self.outputDirectory = outputDirectory
        try? FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)
        decoder = PhotonDecoder(outputDirectory: outputDirectory, equalize: equalize)
    }

    var isDecoderAvailable: Bool {
        lock.withLock { decoder != nil }
    }

    func setEventHandler(_ handler: @escaping @Sendable (Event) -> Void) {
        lock.withLock { onEvent = handler }
    }

    func setLockStableHandler(_ handler: @escaping @Sendable () -> Void) {
        lock.withLock { onLockStable = handler }
    }

    /// Fires once after each stable lock when nothing at all decodes for
    /// `lostLockSeconds`: the frame is gone, or it is still found but no
    /// tile can be read (blur, banding, clipped exposure).
    func setLockLostHandler(_ handler: @escaping @Sendable (LockLossReason) -> Void) {
        lock.withLock { onLockLost = handler }
    }

    /// Ask for one `onLockStable` callback the next time tiles have been
    /// decoding for `stableLockSeconds`.
    func armLockNotification() {
        lock.withLock {
            lockArmed = true
            lostArmed = false
            decodingSince = nil
            lastDecodingFrame = nil
        }
    }

    // MARK: Diagnostic capture

    /// Cheap check for the capture queue: is a capture waiting for frames?
    var isCaptureArmed: Bool {
        captureLock.withLock { capture?.isArmed ?? false }
    }

    /// Record the next `frames` delivered buffers (every `every`-th one)
    /// with their decode results. `header` is completed with the receiver's
    /// own statistics. An earlier capture still collecting is written out
    /// with what it has.
    @discardableResult
    func armCapture(frames: Int, every: Int, header: JSONObject, completion: @escaping DiagnosticCapture.Completion) -> DiagnosticCapture {
        let (status, stats, halted, feed) = lock.withLock { (decoder?.statusSnapshot() ?? ReceiverStatus(), self.stats, self.halted, cameraFeedEnabled) }
        var head = header.value
        head["receiver"] = Self.describe(status: status, stats: stats, halted: halted, cameraFeedEnabled: feed)
        let next = DiagnosticCapture(frames: frames, every: every, header: JSONObject(head), completion: completion)
        let previous = captureLock.withLock { () -> DiagnosticCapture? in
            let old = capture
            capture = next
            return old
        }
        previous?.finishEarly()
        return next
    }

    private static func describe(status: ReceiverStatus, stats: CaptureStats, halted: Bool, cameraFeedEnabled: Bool) -> [String: Any] {
        [
            "halted": halted,
            "cameraFeedEnabled": cameraFeedEnabled,
            "state": Int(status.state.rawValue),
            "framesSeen": status.framesSeen, "framesLocked": status.framesLocked, "framesWithData": status.framesWithData,
            "tilesOK": status.tilesOK, "tilesFailed": status.tilesFailed, "packetsDuplicate": status.packetsDuplicate,
            "symbolsReceived": status.symbolsReceived, "symbolsNeeded": status.symbolsNeeded, "objectLength": status.objectLength,
            "correctedBytes": status.correctedBytes, "codedBytes": status.codedBytes, "displayFramesSeen": status.displayFramesSeen,
            "testTilesOK": status.testTilesOK, "testTilesBad": status.testTilesBad, "testBytes": status.testBytes,
            "displayFrameLoss": status.displayFrameLoss, "channelByteErrorRate": status.channelByteErrorRate,
            "progress": status.progress, "scale": status.scale, "sessionID": status.sessionHex,
            "hasDescriptor": status.hasDescriptor, "cellPx": Int(status.cellPx), "modulePx": Int(status.modulePx),
            "modulation": Int(status.modulation), "rsParity": Int(status.rsParity),
            "captureFPS": stats.captureFPS, "decodeFPS": stats.decodeFPS, "msPerFrame": stats.msPerFrame, "msPerFrameMax": stats.msPerFrameMax,
            "framesDelivered": stats.framesDelivered, "framesDropped": stats.framesDropped, "framesRejected": stats.framesRejected,
            "lastDropReason": stats.lastDropReason, "lastError": stats.lastError, "delivered": stats.delivered.summary,
        ]
    }

    /// Gate the camera path while a debug source is feeding frames.
    func setCameraFeedEnabled(_ enabled: Bool) {
        lock.withLock { cameraFeedEnabled = enabled }
    }

    // MARK: Frames

    /// Capture queue only. The pixel buffer's planes go to Rust untouched.
    /// `meta` is only built by the caller while a diagnostic capture is armed.
    func process(pixelBuffer: CVPixelBuffer, timestamp: Double, meta: FrameMeta? = nil) {
        let capture = captureLock.withLock { self.capture }
        lock.lock()
        defer { lock.unlock() }
        let start = DispatchTime.now().uptimeNanoseconds
        stats.framesDelivered += 1
        windowDelivered += 1
        let buffer = DeliveredBuffer(
            width: CVPixelBufferGetWidth(pixelBuffer), height: CVPixelBufferGetHeight(pixelBuffer),
            pixelFormat: CVPixelBufferGetPixelFormatType(pixelBuffer), planeCount: CVPixelBufferGetPlaneCount(pixelBuffer))
        stats.delivered = buffer
        guard cameraFeedEnabled, !halted, let decoder else {
            record(capture, pixelBuffer, timestamp, meta, nil, halted ? "not pushed: the transfer has finished" : "not pushed: the camera feed is gated", 0)
            idleTick(now: start)
            return
        }
        let outcome = decoder.push(pixelBuffer: pixelBuffer, timestamp: timestamp)
        let end = DispatchTime.now().uptimeNanoseconds
        let milliseconds = Double(end - start) / 1e6
        record(capture, pixelBuffer, timestamp, meta, outcome, nil, milliseconds)
        switch outcome {
        case .success(let result):
            account(milliseconds: milliseconds)
            handle(result, decoder: decoder, buffer: buffer, timestamp: timestamp, now: end, force: false)
        case .failure(let error):
            stats.framesRejected += 1
            stats.lastError = error.description
            idleTick(now: start)
        }
    }

    /// Hand the frame to an armed diagnostic capture and drop the capture
    /// once it has all its frames.
    private func record(_ capture: DiagnosticCapture?, _ pixelBuffer: CVPixelBuffer, _ timestamp: Double, _ meta: FrameMeta?,
                        _ outcome: Result<FrameResult, DecodeError>?, _ note: String?, _ milliseconds: Double) {
        guard let capture else { return }
        capture.record(pixelBuffer: pixelBuffer, timestamp: timestamp, meta: meta, outcome: outcome, note: note, decodeMs: milliseconds)
        if !capture.isArmed {
            captureLock.withLock {
                if self.capture === capture {
                    self.capture = nil
                }
            }
        }
    }

    /// Any queue except main. Used by the debug still-image path and the
    /// loopback self-test; goes through exactly the same bookkeeping.
    func pushBGRA(_ data: UnsafeRawPointer, stride: Int, width: Int, height: Int, timestamp: Double) -> FrameResult? {
        lock.lock()
        defer { lock.unlock() }
        guard !halted, let decoder else { return nil }
        let start = DispatchTime.now().uptimeNanoseconds
        stats.framesDelivered += 1
        windowDelivered += 1
        stats.delivered = DeliveredBuffer(width: width, height: height, pixelFormat: 0, planeCount: 1)
        guard let result = decoder.pushBGRA(data, stride: stride, width: width, height: height, timestamp: timestamp) else {
            stats.framesRejected += 1
            stats.lastError = "decoder rejected the BGRA frame"
            return nil
        }
        let end = DispatchTime.now().uptimeNanoseconds
        account(milliseconds: Double(end - start) / 1e6)
        handle(result, decoder: decoder, buffer: stats.delivered, timestamp: timestamp, now: end, force: true)
        return result
    }

    func noteDroppedFrame(reason: String) {
        lock.withLock {
            stats.framesDropped += 1
            stats.lastDropReason = reason
        }
    }

    // MARK: Control

    /// Forget the current transfer and search again (`pb_rx_reset`).
    func reset() {
        lock.lock()
        defer { lock.unlock() }
        decoder?.reset()
        clearSessionState()
    }

    /// The equaliser switch is a creation-time option of the decoder, so
    /// changing it means a new decoder (and losing any transfer in flight).
    func recreateDecoder(equalize: Bool) {
        lock.lock()
        defer { lock.unlock() }
        decoder = PhotonDecoder(outputDirectory: outputDirectory, equalize: equalize)
        clearSessionState()
    }

    func statusSnapshot() -> ReceiverStatus {
        lock.withLock { decoder?.statusSnapshot() ?? ReceiverStatus() }
    }

    func outputDirectoryPath() -> String {
        lock.withLock { decoder?.outputDirectoryPath() ?? "" }
    }

    func statusMessage() -> String {
        lock.withLock { decoder?.statusMessage() ?? "" }
    }

    // MARK: Internals (lock held)

    private func clearSessionState() {
        halted = false
        decodingSince = nil
        lastDecodingFrame = nil
        uselessSince = nil
        ignoredSince = nil
        lastIgnoredFrame = nil
        testSamples.removeAll()
        stats.testBytesPerSecond = 0
        stats.lastError = ""
        lastEmitted = FrameUpdate()
        lastFrameEmit = 0
        lastStatusEmit = DispatchTime.now().uptimeNanoseconds
        onEvent?(.frame(lastEmitted))
        onEvent?(.status(decoder?.statusSnapshot() ?? ReceiverStatus(), stats))
    }

    private func account(milliseconds: Double) {
        windowDecoded += 1
        windowMsSum += milliseconds
        windowMsMax = max(windowMsMax, milliseconds)
    }

    private func rollWindow(now: UInt64) {
        if windowStart == 0 {
            windowStart = now
            return
        }
        let elapsed = Double(now - windowStart) / 1e9
        guard elapsed >= 1.0 else { return }
        stats.captureFPS = Double(windowDelivered) / elapsed
        stats.decodeFPS = Double(windowDecoded) / elapsed
        stats.msPerFrame = windowDecoded > 0 ? windowMsSum / Double(windowDecoded) : 0
        stats.msPerFrameMax = windowMsMax
        windowStart = now
        windowDelivered = 0
        windowDecoded = 0
        windowMsSum = 0
        windowMsMax = 0
    }

    /// Frames that are not decoded (finished, gated, rejected) still keep
    /// the capture statistics on screen alive.
    private func idleTick(now: UInt64) {
        rollWindow(now: now)
        if now &- lastStatusEmit >= 500_000_000 {
            lastStatusEmit = now
            onEvent?(.status(decoder?.statusSnapshot() ?? ReceiverStatus(), stats))
        }
    }

    private func handle(_ result: FrameResult, decoder: PhotonDecoder, buffer: DeliveredBuffer, timestamp: Double, now: UInt64, force: Bool) {
        let width = buffer.width, height = buffer.height
        trackLock(result, timestamp: timestamp)

        var update = FrameUpdate(
            locked: result.locked, corners: [], tilesOK: result.tilesOK, tilesTotal: result.tilesTotal,
            progress: result.progress, state: result.state, bufferWidth: width, bufferHeight: height,
            pixelFormat: buffer.pixelFormat, planeCount: buffer.planeCount, alreadyReceived: alreadyReceived(result, timestamp: timestamp))
        if result.locked, width > 0, height > 0 {
            update.corners = result.corners.map { CGPoint(x: $0.x / CGFloat(width), y: $0.y / CGFloat(height)) }
        }
        let changed = update.locked != lastEmitted.locked || update.state != lastEmitted.state || update.alreadyReceived != lastEmitted.alreadyReceived
        if changed || force || now &- lastFrameEmit >= Self.frameEmitInterval {
            lastFrameEmit = now
            lastEmitted = update
            onEvent?(.frame(update))
        }

        rollWindow(now: now)
        let finished = result.state.isFinal
        if finished {
            halted = true
        }
        if finished || force || now &- lastStatusEmit >= Self.statusEmitInterval {
            lastStatusEmit = now
            let status = decoder.statusSnapshot()
            updateTestRate(status: status, timestamp: timestamp)
            onEvent?(.status(status, stats))
            if finished {
                onEvent?(.finished(status, outputDirectory: decoder.outputDirectoryPath(), message: decoder.statusMessage()))
            }
        }
    }

    /// The two auto-tune triggers. "Stable" needs data, not just geometry:
    /// at least half the tiles of a frame decoding for `stableLockSeconds`
    /// (short gaps allowed). "Lost" is `lostLockSeconds` without one tile.
    private func trackLock(_ result: FrameResult, timestamp: Double) {
        let decoding = result.locked && result.tilesTotal > 0 && result.tilesOK * 2 >= result.tilesTotal
        if decoding {
            if let last = lastDecodingFrame, timestamp < last {
                decodingSince = nil // timestamps restarted (debug sources)
            }
            let since = decodingSince ?? timestamp
            decodingSince = since
            lastDecodingFrame = timestamp
            if lockArmed, timestamp - since >= Self.stableLockSeconds {
                lockArmed = false
                lostArmed = true
                uselessSince = nil
                onLockStable?()
            }
        } else if let last = lastDecodingFrame, timestamp - last > Self.decodingGapSeconds || timestamp < last {
            decodingSince = nil
            lastDecodingFrame = nil
        }

        if result.tilesOK > 0 {
            uselessSince = nil
        } else {
            if uselessSince == nil || timestamp < (uselessSince ?? timestamp) {
                uselessSince = timestamp
            }
            if lostArmed, let since = uselessSince, timestamp - since >= Self.lostLockSeconds {
                lostArmed = false
                onLockLost?(result.locked ? .nothingDecodes : .noLock)
            }
        }
    }

    /// Tiles decode yet the decoder stays in `searching`: the core only does
    /// that for packets of a session it has already verified (those stay
    /// ignored after a reset, so a looping transmitter is not received twice).
    private func alreadyReceived(_ result: FrameResult, timestamp: Double) -> Bool {
        guard result.state == .searching else {
            ignoredSince = nil
            lastIgnoredFrame = nil
            return false
        }
        if result.locked, result.tilesOK > 0 {
            if let last = lastIgnoredFrame, timestamp < last {
                ignoredSince = nil
            }
            let since = ignoredSince ?? timestamp
            ignoredSince = since
            lastIgnoredFrame = timestamp
            return timestamp - since > Self.alreadyReceivedSeconds
        }
        guard let last = lastIgnoredFrame, let since = ignoredSince, timestamp >= last, timestamp - last <= 1.0 else {
            ignoredSince = nil
            lastIgnoredFrame = nil
            return false
        }
        return last - since > Self.alreadyReceivedSeconds
    }

    private func updateTestRate(status: ReceiverStatus, timestamp: Double) {
        guard status.isTestPattern else {
            testSamples.removeAll()
            stats.testBytesPerSecond = 0
            return
        }
        if let last = testSamples.last, status.testBytes < last.bytes || timestamp < last.time {
            testSamples.removeAll() // a new session restarted the counters
        }
        testSamples.append((timestamp, status.testBytes))
        while let first = testSamples.first, timestamp - first.time > 2.0, testSamples.count > 2 {
            testSamples.removeFirst()
        }
        if let first = testSamples.first, let last = testSamples.last, last.time - first.time >= 0.25 {
            stats.testBytesPerSecond = Double(last.bytes - first.bytes) / (last.time - first.time)
        }
    }
}
