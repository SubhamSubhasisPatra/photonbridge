import XCTest
@testable import PhotonBridge

final class FormatSelectorTests: XCTestCase {
    private func format(_ id: Int, _ w: Int, _ h: Int, fps: Double, pixel: OSType = FormatInfo.fourCC420f, hdr: Bool = false, binned: Bool = false, fov: Float = 70) -> FormatInfo {
        FormatInfo(id: id, width: w, height: h, frameRateRanges: [FrameRateRange(min: 1, max: fps)], fieldOfView: fov, isBinned: binned,
                   pixelFormat: pixel, isHDRSupported: hdr, minISO: 50, maxISO: 6400, minExposureSeconds: 1.0 / 50000, maxExposureSeconds: 1,
                   isMultiCamSupported: false)
    }

    func testPrefers4KWhenTheTargetRateExists() {
        let formats = [format(0, 1920, 1080, fps: 240), format(1, 3840, 2160, fps: 120), format(2, 3840, 2160, fps: 60)]
        let choice = FormatSelector.choose(from: formats, targetFPS: 120, limit: .uhd4K)
        XCTAssertEqual(choice?.format.id, 1)
        XCTAssertEqual(choice?.fps, 120)
        XCTAssertNil(choice?.note)
    }

    func testFallsBackTo1080pWhen4K120IsMissingAndSaysSo() {
        let formats = [format(0, 1920, 1080, fps: 120), format(1, 3840, 2160, fps: 60), format(2, 1280, 720, fps: 240)]
        let choice = FormatSelector.choose(from: formats, targetFPS: 120, limit: .uhd4K)
        XCTAssertEqual(choice?.format.id, 0)
        XCTAssertEqual(choice?.fps, 120)
        XCTAssertNotNil(choice?.note)
    }

    func testLowersTheRateWhenNothingReachesTheTarget() {
        let formats = [format(0, 1920, 1080, fps: 60), format(1, 3840, 2160, fps: 30)]
        let choice = FormatSelector.choose(from: formats, targetFPS: 120, limit: .uhd4K)
        XCTAssertEqual(choice?.format.id, 0)
        XCTAssertEqual(choice?.fps, 60)
        XCTAssertNotNil(choice?.note)
    }

    func testSkips10BitFormatsAndRespectsTheResolutionLimit() {
        let formats = [
            format(0, 3840, 2160, fps: 120, pixel: kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange),
            format(1, 3840, 2160, fps: 60),
            format(2, 1920, 1080, fps: 60, hdr: true),
            format(3, 1920, 1080, fps: 60),
            format(4, 4032, 3024, fps: 60),
        ]
        XCTAssertEqual(FormatSelector.choose(from: formats, targetFPS: 60, limit: .uhd4K)?.format.id, 1)
        XCTAssertEqual(FormatSelector.choose(from: formats, targetFPS: 60, limit: .fullHD)?.format.id, 3)
        XCTAssertNil(FormatSelector.choose(from: [], targetFPS: 60, limit: .uhd4K))
    }

    func testDefaultsTo4KAt60() {
        let preferences = CapturePreferences()
        XCTAssertEqual(preferences.targetFPS, 60)
        XCTAssertEqual(preferences.resolutionLimit, .uhd4K)
        let formats = [format(0, 1920, 1080, fps: 240), format(1, 3840, 2160, fps: 120), format(2, 3840, 2160, fps: 60)]
        let choice = FormatSelector.choose(from: formats, targetFPS: Double(preferences.targetFPS), limit: preferences.resolutionLimit)
        // Same size: the format whose ceiling is the requested rate wins.
        XCTAssertEqual(choice?.format.id, 2)
        XCTAssertEqual(choice?.fps, 60)
    }

    func testPrefersTheFullSensorOverACroppedReadout() {
        let formats = [
            format(0, 3840, 2160, fps: 60, fov: 55),            // cropped
            format(1, 3840, 2160, fps: 60, hdr: true, fov: 73), // full sensor, HDR-capable
            format(2, 3840, 2160, fps: 60, pixel: FormatInfo.fourCC420v, fov: 73),
            format(3, 3840, 2160, fps: 60, fov: 72.8),          // full sensor, plain
        ]
        XCTAssertEqual(FormatSelector.choose(from: formats, targetFPS: 60, limit: .uhd4K)?.format.id, 3)
    }

    func testNeverFallsBackToFormatsTheDecoderCannotRead() {
        let tenBit = [format(0, 3840, 2160, fps: 60, pixel: kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange)]
        XCTAssertNil(FormatSelector.choose(from: tenBit, targetFPS: 60, limit: .uhd4K))
        let videoRange = tenBit + [format(1, 1920, 1080, fps: 60, pixel: FormatInfo.fourCC420v)]
        let choice = FormatSelector.choose(from: videoRange, targetFPS: 60, limit: .uhd4K)
        XCTAssertEqual(choice?.format.id, 1)
        XCTAssertNotNil(choice?.note)
    }
}

/// The camera path: bi-planar 4:2:0 buffers through `push(pixelBuffer:)`,
/// which the BGRA loopback never exercises.
final class NV12Tests: XCTestCase {
    /// A 420f / 420v pixel buffer with padded rows, converted from packed BGRA.
    private func makeBuffer(bgra: [UInt8], width w: Int, height h: Int, format: OSType, padding: Int) throws -> CVPixelBuffer {
        let fullRange = format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        let cw = (w + 1) / 2, ch = (h + 1) / 2
        let yStride = w + padding, cStride = cw * 2 + padding
        let size = yStride * h + cStride * ch
        let memory = UnsafeMutablePointer<UInt8>.allocate(capacity: size)
        memory.initialize(repeating: 0xA5, count: size) // padding must never be read as picture
        func luma(_ x: Int, _ y: Int) -> (Double, Double, Double) {
            let i = (y * w + x) * 4
            let b = Double(bgra[i]), g = Double(bgra[i + 1]), r = Double(bgra[i + 2])
            return (0.299 * r + 0.587 * g + 0.114 * b, (b - (0.299 * r + 0.587 * g + 0.114 * b)) / 1.772, (r - (0.299 * r + 0.587 * g + 0.114 * b)) / 1.402)
        }
        func byte(_ v: Double) -> UInt8 { UInt8(min(max(v.rounded(), 0), 255)) }
        for y in 0..<h {
            for x in 0..<w {
                let l = luma(x, y).0
                memory[y * yStride + x] = byte(fullRange ? l : 16 + l * 219 / 255)
            }
        }
        let chroma = memory + yStride * h
        for cy in 0..<ch {
            for cx in 0..<cw {
                var cb = 0.0, cr = 0.0, n = 0.0
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] where cx * 2 + dx < w && cy * 2 + dy < h {
                    let v = luma(cx * 2 + dx, cy * 2 + dy)
                    cb += v.1
                    cr += v.2
                    n += 1
                }
                chroma[cy * cStride + cx * 2] = byte(128 + (cb / n) * (fullRange ? 1 : 224.0 / 255))
                chroma[cy * cStride + cx * 2 + 1] = byte(128 + (cr / n) * (fullRange ? 1 : 224.0 / 255))
            }
        }
        var bases: [UnsafeMutableRawPointer?] = [UnsafeMutableRawPointer(memory), UnsafeMutableRawPointer(chroma)]
        var widths = [w, cw], heights = [h, ch], strides = [yStride, cStride]
        var buffer: CVPixelBuffer?
        let rc = CVPixelBufferCreateWithPlanarBytes(
            kCFAllocatorDefault, w, h, format, nil, 0, 2, &bases, &widths, &heights, &strides,
            { _, _, _, _, planes in planes?.pointee?.deallocate() }, nil, nil, &buffer)
        guard rc == kCVReturnSuccess, let buffer else {
            memory.deallocate()
            throw XCTSkip("CVPixelBufferCreateWithPlanarBytes failed (\(rc))")
        }
        return buffer
    }

    private func makeDecoder() throws -> (PhotonDecoder, URL) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pb-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return (try XCTUnwrap(PhotonDecoder(outputDirectory: dir, equalize: true)), dir)
    }

    private func checkLocksAndDecodes(format: OSType) throws {
        let frame = try XCTUnwrap(LoopbackSelfTest.renderTestPatternFrame(seq: 0))
        let buffer = try makeBuffer(bgra: frame.bgra, width: frame.width, height: frame.height, format: format, padding: 64)
        XCTAssertEqual(CVPixelBufferGetPixelFormatType(buffer), format)
        XCTAssertEqual(CVPixelBufferGetPlaneCount(buffer), 2)
        XCTAssertGreaterThan(CVPixelBufferGetBytesPerRowOfPlane(buffer, 0), frame.width, "the luma rows must be padded")
        XCTAssertGreaterThan(CVPixelBufferGetBytesPerRowOfPlane(buffer, 1), frame.width, "the chroma rows must be padded")

        let (decoder, dir) = try makeDecoder()
        defer { try? FileManager.default.removeItem(at: dir) }
        let result = try decoder.push(pixelBuffer: buffer, timestamp: 0).get()
        XCTAssertTrue(result.locked)
        XCTAssertEqual(result.corners.count, 4)
        XCTAssertGreaterThan(result.tilesTotal, 0)
        XCTAssertEqual(result.tilesOK, result.tilesTotal, "every tile of a clean 4:2:0 frame should decode")
        XCTAssertEqual(result.state, .receiving)
        // The frame that starts a session resets the cumulative status, so
        // scale and descriptor are reported from the second frame on.
        XCTAssertTrue(try decoder.push(pixelBuffer: buffer, timestamp: 1.0 / 60).get().locked)
        let status = decoder.statusSnapshot()
        XCTAssertTrue(status.isTestPattern)
        XCTAssertEqual(status.testTilesBad, 0)
        XCTAssertEqual(try XCTUnwrap(status.pixelsPerCell), 3, accuracy: 0.1) // balanced: 3 px cells at 1:1
    }

    func testFullRangeBufferWithPaddedStridesLocksAndDecodes() throws {
        try checkLocksAndDecodes(format: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)
    }

    func testVideoRangeBufferWithPaddedStridesLocksAndDecodes() throws {
        try checkLocksAndDecodes(format: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
    }

    func testOtherPixelFormatsAreRejectedWithAReason() throws {
        var buffer: CVPixelBuffer?
        XCTAssertEqual(CVPixelBufferCreate(kCFAllocatorDefault, 64, 64, kCVPixelFormatType_32BGRA, nil, &buffer), kCVReturnSuccess)
        let (decoder, dir) = try makeDecoder()
        defer { try? FileManager.default.removeItem(at: dir) }
        guard case .failure(let error) = decoder.push(pixelBuffer: try XCTUnwrap(buffer), timestamp: 0) else {
            return XCTFail("a BGRA buffer must not be accepted by the 4:2:0 path")
        }
        XCTAssertTrue(error.description.contains("BGRA"), error.description)
    }

    /// The engine path used by the camera, including the delivered-buffer
    /// report, the lock-without-data statistics and a diagnostic capture.
    func testEngineReportsTheDeliveredBufferAndWritesACapture() throws {
        let frame = try XCTUnwrap(LoopbackSelfTest.renderTestPatternFrame(seq: 0))
        let buffer = try makeBuffer(bgra: frame.bgra, width: frame.width, height: frame.height, format: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, padding: 64)
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pb-tests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let engine = ReceiverEngine(outputDirectory: dir, equalize: true)
        let updates = Box<FrameUpdate>()
        let stats = Box<CaptureStats>()
        engine.setEventHandler { event in
            switch event {
            case .frame(let update): updates.set(update)
            case .status(_, let s): stats.set(s)
            case .finished: break
            }
        }

        let written = expectation(description: "capture written")
        let summary = Box<DiagnosticCapture.Summary>()
        XCTAssertFalse(engine.isCaptureArmed)
        engine.armCapture(frames: 2, every: 1, header: JSONObject(["app": "tests", "bad": Double.nan])) { result in
            if case .success(let s) = result {
                summary.set(s)
            }
            written.fulfill()
        }
        XCTAssertTrue(engine.isCaptureArmed)
        var meta = FrameMeta()
        meta.exposureSeconds = 1.0 / 250
        meta.iso = 64
        meta.exif = JSONObject(["w": 1, "note": "say \"hi\""])
        engine.process(pixelBuffer: buffer, timestamp: 1.0, meta: meta)
        engine.process(pixelBuffer: buffer, timestamp: 1.0 + 1.0 / 60, meta: meta)
        XCTAssertFalse(engine.isCaptureArmed)
        wait(for: [written], timeout: 20)

        let update = try XCTUnwrap(updates.value)
        XCTAssertTrue(update.locked)
        XCTAssertEqual(update.pixelFormat, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)
        XCTAssertEqual(update.planeCount, 2)
        XCTAssertEqual(update.bufferWidth, frame.width)
        XCTAssertFalse(update.alreadyReceived)
        XCTAssertEqual(try XCTUnwrap(stats.value).delivered.summary, "\(frame.width)x\(frame.height) 420f")

        let saved = try XCTUnwrap(summary.value)
        defer { try? FileManager.default.removeItem(at: saved.url) }
        XCTAssertEqual(saved.frames, 2)
        XCTAssertEqual(saved.url.pathExtension, "pbcap")
        XCTAssertEqual(saved.url.deletingLastPathComponent().lastPathComponent, "Diagnostics")
        // PB_KEEP_CAPTURE=<path> keeps a copy, to replay it with pbcap_replay.
        if let keep = ProcessInfo.processInfo.environment["PB_KEEP_CAPTURE"], !keep.isEmpty {
            try? FileManager.default.removeItem(atPath: keep)
            try FileManager.default.copyItem(atPath: saved.url.path(percentEncoded: false), toPath: keep)
        }
        let data = try Data(contentsOf: saved.url, options: .mappedIfSafe)
        XCTAssertEqual(Int64(data.count), saved.bytes)
        XCTAssertTrue(data.starts(with: Data("PBCAP1\n".utf8)))
        // header line, then the first frame line, then exactly the plane bytes
        let headerEnd = try XCTUnwrap(data[7...].firstIndex(of: 0x0a))
        let header = try XCTUnwrap(JSONSerialization.jsonObject(with: data[7..<headerEnd]) as? [String: Any])
        XCTAssertEqual(header["frames_captured"] as? Int, 2)
        XCTAssertTrue(header["bad"] is NSNull, "non-finite numbers must not break the JSON")
        let frameEnd = try XCTUnwrap(data[(headerEnd + 1)...].firstIndex(of: 0x0a))
        let first = try XCTUnwrap(JSONSerialization.jsonObject(with: data[(headerEnd + 1)..<frameEnd]) as? [String: Any])
        XCTAssertEqual(first["w"] as? Int, frame.width)
        XCTAssertEqual(first["fourcc"] as? Int, Int(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange))
        XCTAssertEqual(first["rc"] as? Int, 0)
        let planes = try XCTUnwrap(first["planes"] as? [[String: Int]])
        XCTAssertEqual(planes.count, 2)
        XCTAssertEqual(planes[0]["stride"], frame.width + 64)
        XCTAssertEqual(planes[0]["bytes"], (frame.width + 64) * frame.height)
        let result = try XCTUnwrap(first["result"] as? [String: Any])
        XCTAssertEqual(result["locked"] as? Bool, true)
        XCTAssertEqual(result["tiles_ok"] as? Int, update.tilesOK)
        let planeBytes = planes.reduce(0) { $0 + ($1["bytes"] ?? 0) }
        XCTAssertEqual(data[frameEnd + 1 + planeBytes], UInt8(ascii: "{"), "the second frame line follows the planes directly")
    }
}

/// The engine-side triggers that drive auto-tune and the "already received"
/// hint. They cannot be exercised by a camera in the simulator.
final class EngineTriggerTests: XCTestCase {
    /// Forwards to another sink with the clock stretched, so that a short
    /// loopback spans several seconds of capture time.
    private final class StretchedClock: FrameSink {
        let sink: FrameSink
        let factor: Double
        init(_ sink: FrameSink, factor: Double) {
            self.sink = sink
            self.factor = factor
        }
        func pushBGRA(_ data: UnsafeRawPointer, stride: Int, width: Int, height: Int, timestamp: Double) -> FrameResult? {
            sink.pushBGRA(data, stride: stride, width: width, height: height, timestamp: timestamp * factor)
        }
        func statusSnapshot() -> ReceiverStatus { sink.statusSnapshot() }
        func outputDirectoryPath() -> String { sink.outputDirectoryPath() }
        func statusMessage() -> String { sink.statusMessage() }
    }

    private func makeEngine() -> (ReceiverEngine, URL) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pb-tests-\(UUID().uuidString)", isDirectory: true)
        return (ReceiverEngine(outputDirectory: dir, equalize: true), dir)
    }

    func testStableFiresOnlyOnceTilesDecodeAndLostAfterNothingDecodes() throws {
        let (engine, dir) = makeEngine()
        defer { try? FileManager.default.removeItem(at: dir) }
        let stable = Counter()
        let lost = Box<ReceiverEngine.LockLossReason>()
        let lostCount = Counter()
        engine.setLockStableHandler { stable.increment() }
        engine.setLockLostHandler { reason in
            lost.set(reason)
            lostCount.increment()
        }

        // Not armed: nothing fires however long tiles decode.
        XCTAssertTrue(LoopbackSelfTest.run(kind: .testPattern, sink: StretchedClock(engine, factor: 2)).passed)
        XCTAssertEqual(stable.value, 0)

        // Armed: 90 frames over 3 s of decoding tiles fire it exactly once.
        engine.reset()
        engine.armLockNotification()
        XCTAssertTrue(LoopbackSelfTest.run(kind: .testPattern, sink: StretchedClock(engine, factor: 2)).passed)
        XCTAssertEqual(stable.value, 1)
        XCTAssertEqual(lostCount.value, 0)

        // Then nothing but an empty picture: "lost" after 1.5 s, not before.
        let w = 640, h = 360
        let black = [UInt8](repeating: 0, count: w * h * 4)
        var t = 3.0
        while t < 4.4 {
            _ = black.withUnsafeBytes { engine.pushBGRA($0.baseAddress!, stride: w * 4, width: w, height: h, timestamp: t) }
            t += 0.1
        }
        XCTAssertEqual(lostCount.value, 0)
        while t < 5.0 {
            _ = black.withUnsafeBytes { engine.pushBGRA($0.baseAddress!, stride: w * 4, width: w, height: h, timestamp: t) }
            t += 0.1
        }
        XCTAssertEqual(lostCount.value, 1)
        if case .noLock? = lost.value {} else {
            XCTFail("an empty picture is a lost lock, not a lock without data")
        }
        XCTAssertEqual(stable.value, 1)
    }

    /// Keeps the first frames pushed through it, to show them again later.
    private final class RecordingSink: FrameSink {
        let sink: FrameSink
        private(set) var frames: [(pixels: [UInt8], stride: Int, width: Int, height: Int)] = []
        init(_ sink: FrameSink) {
            self.sink = sink
        }
        func pushBGRA(_ data: UnsafeRawPointer, stride: Int, width: Int, height: Int, timestamp: Double) -> FrameResult? {
            if frames.count < 6 {
                frames.append((Array(UnsafeRawBufferPointer(start: data, count: stride * height)), stride, width, height))
            }
            return sink.pushBGRA(data, stride: stride, width: width, height: height, timestamp: timestamp)
        }
        func statusSnapshot() -> ReceiverStatus { sink.statusSnapshot() }
        func outputDirectoryPath() -> String { sink.outputDirectoryPath() }
        func statusMessage() -> String { sink.statusMessage() }
    }

    func testAVerifiedTransferIsReportedAsAlreadyReceivedAfterReset() throws {
        let (engine, dir) = makeEngine()
        defer { try? FileManager.default.removeItem(at: dir) }
        let flagged = Counter()
        engine.setEventHandler { event in
            if case .frame(let update) = event, update.alreadyReceived {
                XCTAssertEqual(update.state, .searching)
                XCTAssertGreaterThan(update.tilesOK, 0)
                flagged.increment()
            }
        }
        let recorder = RecordingSink(engine)
        XCTAssertTrue(LoopbackSelfTest.run(kind: .files, sink: recorder).passed)
        XCTAssertEqual(flagged.value, 0)
        XCTAssertGreaterThan(recorder.frames.count, 0)

        // "Receive another" while the computer still loops the same transfer.
        engine.reset()
        func show(_ index: Int, at time: Double) throws -> FrameResult {
            let frame = recorder.frames[index % recorder.frames.count]
            return try XCTUnwrap(frame.pixels.withUnsafeBytes {
                engine.pushBGRA($0.baseAddress!, stride: frame.stride, width: frame.width, height: frame.height, timestamp: time)
            })
        }
        for i in 0...20 { // 0 ... 2.0 s: tiles decode, nothing is received, no verdict yet
            let result = try show(i, at: Double(i) * 0.1)
            XCTAssertTrue(result.locked)
            XCTAssertGreaterThan(result.tilesOK, 0)
            XCTAssertEqual(result.state, .searching, "a verified session must not be received twice")
        }
        XCTAssertEqual(flagged.value, 0)
        for i in 21...30 {
            XCTAssertEqual(try show(i, at: Double(i) * 0.1).state, .searching)
        }
        XCTAssertEqual(flagged.value, 10)
        let status = engine.statusSnapshot()
        XCTAssertEqual(status.symbolsReceived, 0)
        // Frames of a finished session are not this receiver's: no tile statistics.
        XCTAssertEqual(status.tilesOK + status.tilesFailed, 0)
    }
}

private final class Box<T: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: T?
    var value: T? { lock.withLock { stored } }
    func set(_ value: T) { lock.withLock { stored = value } }
}

/// End-to-end through the C interface on the iOS (simulator) slice of the
/// Rust core: files -> coded frames -> decoder -> verified files.
final class LoopbackTests: XCTestCase {
    private func makeDecoder() throws -> (PhotonDecoder, URL) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pb-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let decoder = try XCTUnwrap(PhotonDecoder(outputDirectory: dir, equalize: true))
        return (decoder, dir)
    }

    func testCoreIsLinked() throws {
        XCTAssertTrue(PhotonDecoder.coreVersion.contains("PhotonBridge"))
        let (decoder, dir) = try makeDecoder()
        defer { try? FileManager.default.removeItem(at: dir) }
        let status = decoder.statusSnapshot()
        XCTAssertEqual(status.state, .searching)
        XCTAssertEqual(status.framesSeen, 0)
        XCTAssertEqual(decoder.outputDirectoryPath(), "")
    }

    func testFileTransferLoopbackVerifies() throws {
        let (decoder, dir) = try makeDecoder()
        defer { try? FileManager.default.removeItem(at: dir) }
        let report = LoopbackSelfTest.run(kind: .files, sink: decoder)
        XCTAssertTrue(report.passed, report.summary)
        let status = decoder.statusSnapshot()
        XCTAssertEqual(status.state, .complete)
        XCTAssertGreaterThan(status.goodputBitsPerSecond, 0)
        XCTAssertEqual(TransferStore.files(in: URL(fileURLWithPath: decoder.outputDirectoryPath())).count, 3)
        decoder.reset()
        XCTAssertEqual(decoder.statusSnapshot().state, .searching)
    }

    func testTestPatternLoopbackVerifies() throws {
        let (decoder, dir) = try makeDecoder()
        defer { try? FileManager.default.removeItem(at: dir) }
        let report = LoopbackSelfTest.run(kind: .testPattern, sink: decoder)
        XCTAssertTrue(report.passed, report.summary)
        XCTAssertTrue(decoder.statusSnapshot().isTestPattern)
    }

    func testEngineHaltsAfterCompletionAndReportsOnce() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pb-tests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let engine = ReceiverEngine(outputDirectory: dir, equalize: true)
        let finished = Counter()
        engine.setEventHandler { event in
            if case .finished(let status, let output, _) = event {
                XCTAssertEqual(status.state, .complete)
                XCTAssertFalse(output.isEmpty)
                finished.increment()
            }
        }
        let report = LoopbackSelfTest.run(kind: .files, sink: engine)
        XCTAssertTrue(report.passed, report.summary)
        XCTAssertEqual(finished.value, 1)
        // A finished engine refuses further frames until it is reset.
        var pixel: [UInt8] = [0, 0, 0, 255]
        XCTAssertNil(engine.pushBGRA(&pixel, stride: 4, width: 1, height: 1, timestamp: 99))
        engine.reset()
        XCTAssertEqual(engine.statusSnapshot().state, .searching)
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.withLock { count } }
    func increment() { lock.withLock { count += 1 } }
}
