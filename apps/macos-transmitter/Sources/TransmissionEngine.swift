import Foundation
import Metal
import QuartzCore

/// Paces the endless coded stream onto a CAMetalLayer.
///
/// Threads:
///   * the display-link thread calls `tick` once per refresh; it only picks
///     the texture to show, encodes one draw and presents;
///   * a serial render queue asks the core for upcoming frames (up to
///     `lookahead` ahead of the one on screen) and uploads them with
///     `MTLTexture.replace`.
/// Pixel memory is allocated once in `init`: one CPU buffer and a ring of
/// `ringSize` textures. Frame `n` lives in texture `n % ringSize`, so a
/// texture is only rewritten `ringSize - lookahead` data frames after it was
/// last drawn, and the upload additionally waits for the last command buffer
/// that sampled it — a frame on screen can never be half old, half new.
///
/// Pacing counts refreshes instead of following the clock: a data frame is
/// replaced only after it has been presented for `hold` refreshes. If a
/// refresh is missed, the frame stays up longer; it is never shortened, which
/// is what the camera on the other side cares about.
final class TransmissionEngine {
    struct Snapshot {
        var dataFrames: UInt64 = 0          // data frames put on screen so far
        var refreshes: UInt64 = 0           // display-link callbacks handled
        var lateFrames: UInt64 = 0          // data frames whose pixels were not ready when due
        var lateRefreshes: UInt64 = 0       // extra refreshes spent waiting for those
        var droppedRefreshes: UInt64 = 0    // missed callbacks + drawables unavailable / not presented
        var measuredDataFPS: Double = 0     // from presentation timestamps, last ~1.5 s
        var measuredRefreshHz: Double = 0
        var presentationTimestampsAvailable = false
        var averageRenderMs: Double = 0     // core render + texture upload, per data frame
        var maxRenderMs: Double = 0
        var averageCoreMs: Double = 0       // pb_tx_render alone
        var maxCoreMs: Double = 0
        var averageUploadMs: Double = 0     // MTLTexture.replace alone
        var maxUploadMs: Double = 0
        var elapsed: Double = 0
        var finished = false                // the stop-after limit was reached
        var renderFailed = false            // the core refused to render a frame
        // Diagnostics for `--transmit-test` (cheap: a few compares per refresh).
        var tickIntervalMinMs: Double = 0   // spacing of display-link callbacks (link timestamps)
        var tickIntervalMaxMs: Double = 0
        var tickDurationMinMs: Double = 0   // refresh period the display link itself reports
        var tickDurationMaxMs: Double = 0
        var presentIntervalMinMs: Double = 0   // spacing of drawables on the glass (presentedTime)
        var presentIntervalMaxMs: Double = 0
        var presentIntervalMeanMs: Double = 0
        var presentedDrawables: UInt64 = 0
        var frameIntervalMinMs: Double = 0     // spacing of *new data frames* on the glass
        var frameIntervalMaxMs: Double = 0
        var frameIntervalMeanMs: Double = 0
        /// Presentation intervals of new data frames, bucketed by whole refreshes
        /// (index = refreshes held, last bucket = that many or more).
        var frameHoldHistogram: [UInt64] = Array(repeating: 0, count: 17)
        /// Display-link callback spacing and on-glass drawable spacing in units
        /// of half a nominal refresh (ProMotion's 4.17 ms granularity at 120 Hz).
        var tickIntervalHistogram: [UInt64] = Array(repeating: 0, count: 17)
        var presentIntervalHistogram: [UInt64] = Array(repeating: 0, count: 17)
        var nextDrawableMaxMs: Double = 0   // time the display-link thread spent in nextDrawable()
        var nextDrawableMeanMs: Double = 0
        var tickHandlerMaxMs: Double = 0    // whole callback, including encode + commit
        var tickHandlerMeanMs: Double = 0
        var presentLatencyMeanMs: Double = 0   // presentedTime - display link targetTimestamp
        var presentLatencyRecentMinMs: Double = 0
        /// Refreshes a data frame was kept beyond its hold because its own
        /// drawable reached the glass late / had not been confirmed yet.
        var extraRefreshesLatePresent: UInt64 = 0
        var extraRefreshesUnconfirmed: UInt64 = 0
    }

    // Frames are deterministic, so rendering further ahead costs only memory
    // (ringSize × width × height × 4 bytes of texture). Four frames of
    // look-ahead ride out render-time spikes of several frame periods, which
    // do happen: the core renders on a thread pool and is sensitive to other
    // load on the machine.
    static let ringSize = 6
    static let lookahead = 4

    let session: TxSession
    let hold: Int
    /// Stop after this many data frames (nil = until stopped).
    let frameLimit: UInt64?
    /// Called once on the main queue when `frameLimit` is reached or the core
    /// fails to render.
    var onFinished: (() -> Void)?
    /// Diagnostics (`--transmit-test --freeze`): when set, every data frame
    /// shows the pixels of this one frame_seq, through the normal pacing,
    /// render and upload path. Set before `prime()`.
    var freezeFrame: UInt32?
    /// false (default): a drawable is presented only when the picture changes,
    /// i.e. once per data frame; the display link is used purely as a refresh
    /// counter. true: a drawable is presented on every refresh (the original
    /// behaviour). Presenting every refresh makes the display-link thread wait
    /// in `nextDrawable()` whenever the window server is a frame behind, and
    /// on a 120 Hz panel that was measured to halve every other callback
    /// (80 callbacks/s), stretching each data frame from 4 to 6 refreshes.
    /// Set before the display link starts.
    var presentsEveryRefresh = false

    private let renderer: QuadRenderer
    private let layer: CAMetalLayer
    private let textures: [MTLTexture]
    private let renderQueue = DispatchQueue(label: "dev.photonbridge.render", qos: .userInteractive)

    private let pixelBuffer: UnsafeMutableRawPointer
    private let pixelBufferLength: Int
    private let stride: Int

    // All mutable state below is guarded by `lock`.
    private let lock = UnfairLock()
    private var stopped = false
    private var finished = false
    private var finishNotified = false
    private var renderFailed = false
    private var displayed: Int64 = -1          // frame_seq on screen
    private var readyThrough: Int64 = -1       // highest frame_seq uploaded
    private var scheduledThrough: Int64 = -1   // highest frame_seq queued for render
    private var ticksOnCurrent = 0
    private var lateCountedForCurrent = false
    private var lastCommandBuffers: [MTLCommandBuffer?]
    private var stats = Snapshot()
    private var startTime: CFTimeInterval = 0
    private var lastTargetTimestamp: CFTimeInterval = 0
    private var renderSecondsTotal: Double = 0
    private var coreSecondsTotal: Double = 0
    private var rendersDone: UInt64 = 0
    private var presentedOK: UInt64 = 0
    private var lastTickTimestamp: CFTimeInterval = 0
    private var lastPresentedTime: CFTimeInterval = 0
    private var firstPresentedTime: CFTimeInterval = 0
    private var lastFramePresentedTime: CFTimeInterval = 0
    private var firstFramePresentedTime: CFTimeInterval = 0
    private var framePresentIntervals: UInt64 = 0
    private var lastTickDuration: CFTimeInterval = 0
    private var nextDrawableSeconds: Double = 0
    private var tickHandlerSeconds: Double = 0
    /// frame_seq shown by the last drawable that was committed (-1 = black,
    /// Int64.min = nothing committed yet).
    private var lastDrawnFrame = Int64.min
    /// The last drawable for the current picture did not make it; draw again.
    private var redrawRequested = false
    /// When the data frame now on screen reached the glass (0 = not confirmed yet).
    private var currentPresentedAt: CFTimeInterval = 0
    /// Presentation latency of recent drawables: `presentedTime` minus the
    /// display link's `targetTimestamp` at commit (the window server may take
    /// one refresh more than the link predicts, steadily or now and then).
    private var latencyRing = [Double](repeating: 0, count: 32)
    private var latencyCount = 0
    private var minRecentLatency: Double = 0
    private var latencyTotal: Double = 0
    // Fixed-size rings of timestamps for the rate read-outs (no allocation per frame).
    private var frameTimes = TimestampRing(capacity: 512)
    private var refreshTimes = TimestampRing(capacity: 512)

    init(session: TxSession, renderer: QuadRenderer, layer: CAMetalLayer, hold: Int, frameLimit: UInt64?) throws {
        self.session = session
        self.renderer = renderer
        self.layer = layer
        self.hold = max(1, hold)
        // frame_seq is a u32 in the core; never run past it.
        let hardLimit = UInt64(UInt32.max)
        self.frameLimit = frameLimit.map { min($0, hardLimit) } ?? hardLimit

        let (width, height) = (session.width, session.height)
        guard width > 0, height > 0 else {
            throw QuadRenderer.Failure(message: "The session has an empty active region.")
        }
        stride = width * 4
        pixelBufferLength = stride * height
        var memory: UnsafeMutableRawPointer?
        guard posix_memalign(&memory, Int(getpagesize()), pixelBufferLength) == 0, let memory else {
            throw QuadRenderer.Failure(message: "Out of memory for the frame buffer.")
        }
        pixelBuffer = memory
        do {
            textures = try (0..<Self.ringSize).map { _ in try renderer.makeFrameTexture(width: width, height: height) }
        } catch {
            free(memory)
            throw error
        }
        lastCommandBuffers = Array(repeating: nil, count: Self.ringSize)

        // Warm-up: fault in the CPU buffer and every texture's storage now, so
        // the first real uploads are not slowed down by first-touch costs.
        memset(pixelBuffer, 0, pixelBufferLength)
        for texture in textures {
            texture.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0, withBytes: pixelBuffer,
                            bytesPerRow: stride)
        }
    }

    deinit {
        free(pixelBuffer)
    }

    /// Queues the first frames so they are ready before the first refresh.
    func prime() {
        lock.lock()
        scheduleLocked()
        lock.unlock()
    }

    /// Blocks until the frames queued by `prime` have been rendered and
    /// uploaded (or the timeout passes). Returns whether they are ready.
    func waitUntilPrimed(timeout: TimeInterval) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            lock.lock()
            let ready = (scheduledThrough >= 0 && readyThrough >= scheduledThrough) || renderFailed
            lock.unlock()
            if ready { return true }
            usleep(2000)
        }
        return false
    }

    /// Makes further ticks and queued renders no-ops. Call after the display
    /// link has been stopped.
    func stop() {
        lock.lock()
        stopped = true
        for index in lastCommandBuffers.indices { lastCommandBuffers[index] = nil }
        lock.unlock()
    }

    func snapshot() -> Snapshot {
        lock.lock()
        defer { lock.unlock() }
        var result = stats
        result.finished = finished
        result.renderFailed = renderFailed
        result.presentationTimestampsAvailable = presentedOK > 0
        if rendersDone > 0 {
            result.averageRenderMs = renderSecondsTotal / Double(rendersDone) * 1000
            result.averageCoreMs = coreSecondsTotal / Double(rendersDone) * 1000
            result.averageUploadMs = (renderSecondsTotal - coreSecondsTotal) / Double(rendersDone) * 1000
        }
        let now = CACurrentMediaTime()
        result.elapsed = startTime > 0 ? now - startTime : 0
        result.measuredDataFPS = frameTimes.rate(now: now, window: 1.5)
        result.measuredRefreshHz = refreshTimes.rate(now: now, window: 1.5)
        result.presentedDrawables = presentedOK
        if latencyCount > 0 { result.presentLatencyMeanMs = latencyTotal / Double(latencyCount) * 1000 }
        result.presentLatencyRecentMinMs = minRecentLatency * 1000
        if stats.refreshes > 0 {
            result.nextDrawableMeanMs = nextDrawableSeconds / Double(stats.refreshes) * 1000
            result.tickHandlerMeanMs = tickHandlerSeconds / Double(stats.refreshes) * 1000
        }
        if presentedOK > 1 {
            result.presentIntervalMeanMs = (lastPresentedTime - firstPresentedTime) / Double(presentedOK - 1) * 1000
        }
        if framePresentIntervals > 0 {
            result.frameIntervalMeanMs = (lastFramePresentedTime - firstFramePresentedTime)
                / Double(framePresentIntervals) * 1000
        }
        return result
    }

    // MARK: Display-link thread

    func tick(_ tick: DisplayTicker.Tick) {
        lock.lock()
        if stopped {
            lock.unlock()
            return
        }
        if startTime == 0 { startTime = tick.timestamp }
        stats.refreshes += 1
        if lastTickTimestamp > 0 {
            let interval = (tick.timestamp - lastTickTimestamp) * 1000
            stats.tickIntervalMinMs = stats.tickIntervalMinMs == 0 ? interval : min(stats.tickIntervalMinMs, interval)
            stats.tickIntervalMaxMs = max(stats.tickIntervalMaxMs, interval)
            if tick.duration > 0 {
                let halves = Int(((tick.timestamp - lastTickTimestamp) / (tick.duration / 2)).rounded())
                stats.tickIntervalHistogram[min(max(halves, 0), stats.tickIntervalHistogram.count - 1)] += 1
            }
        }
        lastTickTimestamp = tick.timestamp
        let durationMs = tick.duration * 1000
        stats.tickDurationMinMs = stats.tickDurationMinMs == 0 ? durationMs : min(stats.tickDurationMinMs, durationMs)
        stats.tickDurationMaxMs = max(stats.tickDurationMaxMs, durationMs)
        lastTickDuration = tick.duration

        // A gap of more than one period between consecutive targets means the
        // callback was not delivered for some refreshes.
        if lastTargetTimestamp > 0, tick.duration > 0 {
            let periods = (tick.targetTimestamp - lastTargetTimestamp) / tick.duration
            if periods > 1.5 { stats.droppedRefreshes += UInt64(periods.rounded()) - 1 }
        }
        lastTargetTimestamp = tick.targetTimestamp

        var isNewFrame = false
        if !finished {
            // A data frame is replaced after `hold` refreshes. When drawables
            // are presented only on change, also make sure it has really been
            // on the glass that long: the window server may put a drawable up
            // a refresh or more late, and the next one must then wait too, or
            // the late frame would be visible for less than its hold time.
            // The next drawable is assumed to be as quick as the quickest
            // recent one (`minRecentLatency`), so a steady extra refresh of
            // latency costs nothing and only a frame that was later than usual
            // makes its successor wait. On a variable-refresh (ProMotion) panel
            // drawables land on a half-refresh grid, so half a refresh of
            // slack is allowed: the guarantee is hold - 1/2 refresh. (A tighter
            // bound made one early drawable delay the 32 frames after it.)
            var heldLongEnough = ticksOnCurrent >= hold
            if heldLongEnough, !presentsEveryRefresh, displayed >= 0, presentedOK > 0, tick.duration > 0,
               ticksOnCurrent < hold + 30 { // never wait for feedback for more than 30 extra refreshes
                if currentPresentedAt <= 0 {
                    // Not confirmed on the glass yet (or the feedback is late).
                    heldLongEnough = false
                    stats.extraRefreshesUnconfirmed += 1
                } else if tick.targetTimestamp + minRecentLatency - currentPresentedAt
                            < (Double(hold) - 0.6) * tick.duration {
                    heldLongEnough = false
                    stats.extraRefreshesLatePresent += 1
                }
            }
            if displayed < 0 || heldLongEnough {
                let next = displayed + 1
                if let frameLimit, UInt64(next) >= frameLimit {
                    finished = true
                } else if renderFailed && readyThrough < next {
                    finished = true
                } else if readyThrough >= next {
                    displayed = next
                    currentPresentedAt = 0
                    ticksOnCurrent = 0
                    lateCountedForCurrent = false
                    isNewFrame = true
                    stats.dataFrames += 1
                    scheduleLocked()
                } else if displayed >= 0 {
                    // The next frame is due but its pixels are not uploaded
                    // yet: keep showing the current one for another refresh.
                    if !lateCountedForCurrent {
                        lateCountedForCurrent = true
                        stats.lateFrames += 1
                    }
                    stats.lateRefreshes += 1
                }
            }
            ticksOnCurrent += 1
        }
        _ = isNewFrame
        let showing: Int64 = finished ? -1 : displayed
        let notify = finished && !finishNotified
        if notify { finishNotified = true }
        // The first drawable that carries this picture (also after a failed
        // attempt) is the one whose presentation time dates the data frame.
        let firstDrawOfPicture = showing != lastDrawnFrame
        let mustDraw = presentsEveryRefresh || firstDrawOfPicture || redrawRequested
        if mustDraw { redrawRequested = false }
        if !presentsEveryRefresh {
            // Refresh rate read-out = the display link's own cadence.
            refreshTimes.append(tick.timestamp)
        }
        lock.unlock()

        if mustDraw {
            draw(frame: showing, isNewFrame: firstDrawOfPicture, tick: tick)
        }

        if notify {
            DispatchQueue.main.async { [weak self] in self?.onFinished?() }
        }
    }

    private func draw(frame: Int64, isNewFrame: Bool, tick: DisplayTicker.Tick) {
        // Blocks (up to 1 s) if every drawable is still queued for display.
        let drawBegan = CACurrentMediaTime()
        let acquired = layer.nextDrawable()
        let waited = CACurrentMediaTime() - drawBegan
        defer {
            let total = CACurrentMediaTime() - drawBegan
            lock.lock()
            nextDrawableSeconds += waited
            tickHandlerSeconds += total
            stats.nextDrawableMaxMs = max(stats.nextDrawableMaxMs, waited * 1000)
            stats.tickHandlerMaxMs = max(stats.tickHandlerMaxMs, total * 1000)
            lock.unlock()
        }
        guard let drawable = acquired,
              let commandBuffer = renderer.commandQueue.makeCommandBuffer() else {
            lock.lock()
            stats.droppedRefreshes += 1
            redrawRequested = true
            lock.unlock()
            return
        }
        let slot = frame >= 0 ? Int(frame % Int64(Self.ringSize)) : -1
        renderer.encode(into: commandBuffer, target: drawable.texture, source: slot >= 0 ? textures[slot] : nil)

        let fallbackTime = tick.targetTimestamp
        drawable.addPresentedHandler { [weak self] presented in
            self?.didPresent(time: presented.presentedTime, fallbackTime: fallbackTime, isNewFrame: isNewFrame,
                             frame: frame)
        }
        // displaySyncEnabled is on, so this lands on the next vertical blank.
        commandBuffer.present(drawable)
        commandBuffer.commit()

        lock.lock()
        lastDrawnFrame = frame
        if slot >= 0, !stopped { lastCommandBuffers[slot] = commandBuffer }
        lock.unlock()
    }

    /// Called by Metal on an arbitrary thread once the drawable has (or has
    /// not) reached the display. `time == 0` means it was never shown.
    private func didPresent(time: CFTimeInterval, fallbackTime: CFTimeInterval, isNewFrame: Bool, frame: Int64) {
        lock.lock()
        defer { lock.unlock() }
        if time > 0 {
            presentedOK += 1
            if presentsEveryRefresh { refreshTimes.append(time) }
            let latency = time - fallbackTime
            latencyRing[latencyCount % latencyRing.count] = latency
            latencyCount += 1
            latencyTotal += latency
            // Until a few drawables have been timed, assume the best case (the
            // link's own prediction): the first drawable of a new window is
            // often slower than the ones that follow.
            minRecentLatency = latencyCount < 4
                ? min(0, latencyRing[0..<latencyCount].min() ?? 0)
                : (latencyRing[0..<min(latencyCount, latencyRing.count)].min() ?? 0)
            if isNewFrame { frameTimes.append(time) }
            if lastPresentedTime > 0 {
                let interval = (time - lastPresentedTime) * 1000
                stats.presentIntervalMinMs = stats.presentIntervalMinMs == 0 ? interval : min(stats.presentIntervalMinMs, interval)
                stats.presentIntervalMaxMs = max(stats.presentIntervalMaxMs, interval)
                if lastTickDuration > 0 {
                    let halves = Int(((time - lastPresentedTime) / (lastTickDuration / 2)).rounded())
                    stats.presentIntervalHistogram[min(max(halves, 0), stats.presentIntervalHistogram.count - 1)] += 1
                }
            } else {
                firstPresentedTime = time
            }
            lastPresentedTime = time
            if isNewFrame, frame == displayed { currentPresentedAt = time }
            if isNewFrame {
                if lastFramePresentedTime > 0 {
                    let seconds = time - lastFramePresentedTime
                    let interval = seconds * 1000
                    stats.frameIntervalMinMs = stats.frameIntervalMinMs == 0 ? interval : min(stats.frameIntervalMinMs, interval)
                    stats.frameIntervalMaxMs = max(stats.frameIntervalMaxMs, interval)
                    framePresentIntervals += 1
                    if lastTickDuration > 0 {
                        let held = Int((seconds / lastTickDuration).rounded())
                        stats.frameHoldHistogram[min(max(held, 0), stats.frameHoldHistogram.count - 1)] += 1
                    }
                } else {
                    firstFramePresentedTime = time
                }
                lastFramePresentedTime = time
            }
        } else if presentedOK > 0 {
            // Presentation feedback works on this layer, so a zero really is a
            // drawable that never made it to the glass.
            stats.droppedRefreshes += 1
            // If that was the drawable carrying the current picture, the
            // screen still shows the previous one: present it again on the
            // next refresh (and date the data frame from that attempt).
            if lastDrawnFrame == frame { lastDrawnFrame = Int64.min }
        } else {
            // No presentation feedback (e.g. a layer that is not on screen):
            // fall back to the display link's target time for the rates.
            if presentsEveryRefresh { refreshTimes.append(fallbackTime) }
            if isNewFrame { frameTimes.append(fallbackTime) }
        }
    }

    // MARK: Render queue

    /// Queues renders up to `lookahead` frames past the one on screen.
    /// Requires `lock`.
    private func scheduleLocked() {
        guard !stopped, !renderFailed else { return }
        while scheduledThrough < displayed + Int64(Self.lookahead) {
            let next = scheduledThrough + 1
            if let frameLimit, UInt64(next) >= frameLimit { break }
            scheduledThrough = next
            renderQueue.async { [self] in renderAndUpload(frame: next) }
        }
    }

    private func renderAndUpload(frame: Int64) {
        let slot = Int(frame % Int64(Self.ringSize))
        lock.lock()
        let abandoned = stopped || renderFailed
        let pending = lastCommandBuffers[slot]
        lastCommandBuffers[slot] = nil
        lock.unlock()
        if abandoned { return }

        // The GPU may still be sampling this texture for a refresh that was
        // committed a moment ago; let that finish before overwriting it.
        pending?.waitUntilCompleted()

        let began = CACurrentMediaTime()
        let status = session.render(frame: freezeFrame ?? UInt32(frame), into: pixelBuffer.assumingMemoryBound(to: UInt8.self),
                                    length: pixelBufferLength, stride: stride)
        let coreSeconds = CACurrentMediaTime() - began
        if status == 0 {
            textures[slot].replace(region: MTLRegionMake2D(0, 0, session.width, session.height), mipmapLevel: 0,
                                   withBytes: pixelBuffer, bytesPerRow: stride)
        }
        let seconds = CACurrentMediaTime() - began

        lock.lock()
        if status == 0 {
            readyThrough = frame
            rendersDone += 1
            renderSecondsTotal += seconds
            coreSecondsTotal += coreSeconds
            stats.maxRenderMs = max(stats.maxRenderMs, seconds * 1000)
            stats.maxCoreMs = max(stats.maxCoreMs, coreSeconds * 1000)
            stats.maxUploadMs = max(stats.maxUploadMs, (seconds - coreSeconds) * 1000)
        } else {
            renderFailed = true
        }
        lock.unlock()
    }
}

/// Fixed-capacity ring of timestamps; `rate` is events per second over the
/// most recent `window` seconds.
struct TimestampRing {
    private var values: [CFTimeInterval]
    private var next = 0
    private var filled = 0

    init(capacity: Int) {
        values = Array(repeating: 0, count: capacity)
    }

    mutating func append(_ value: CFTimeInterval) {
        values[next] = value
        next = (next + 1) % values.count
        filled = min(filled + 1, values.count)
    }

    func rate(now: CFTimeInterval, window: CFTimeInterval) -> Double {
        var newest = -Double.infinity
        var oldest = Double.infinity
        var count = 0
        for index in 0..<filled {
            let value = values[index]
            if value >= now - window {
                count += 1
                newest = max(newest, value)
                oldest = min(oldest, value)
            }
        }
        guard count >= 2, newest > oldest else { return 0 }
        return Double(count - 1) / (newest - oldest)
    }
}

/// `os_unfair_lock` with a stable heap address (taking `&` of a Swift stored
/// property is not guaranteed to give one).
final class UnfairLock {
    private let pointer: UnsafeMutablePointer<os_unfair_lock>

    init() {
        pointer = .allocate(capacity: 1)
        pointer.initialize(to: os_unfair_lock())
    }

    deinit {
        pointer.deinitialize(count: 1)
        pointer.deallocate()
    }

    func lock() { os_unfair_lock_lock(pointer) }
    func unlock() { os_unfair_lock_unlock(pointer) }
}
