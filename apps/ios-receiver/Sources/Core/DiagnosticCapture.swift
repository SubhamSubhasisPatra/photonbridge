import CoreVideo
import Foundation

/// A JSON-style dictionary that is handed between queues. The values are
/// plain Foundation property-list types and are never mutated after creation.
struct JSONObject: @unchecked Sendable {
    var value: [String: Any]

    init(_ value: [String: Any] = [:]) {
        self.value = value
    }

    /// Recursively reduce `any` to something `JSONSerialization` accepts:
    /// non-finite numbers become null, unknown types become their description.
    static func clean(_ any: Any) -> Any {
        switch any {
        case let dictionary as [String: Any]:
            return dictionary.mapValues { clean($0) }
        case let dictionary as NSDictionary:
            var out: [String: Any] = [:]
            for (key, value) in dictionary {
                out["\(key)"] = clean(value)
            }
            return out
        case let array as [Any]:
            return array.map { clean($0) }
        case let string as String:
            return string
        case let number as NSNumber:
            if CFGetTypeID(number) == CFBooleanGetTypeID() {
                return number
            }
            return number.doubleValue.isFinite ? number : NSNull()
        case is NSNull:
            return NSNull()
        default:
            return String(describing: any)
        }
    }

    /// One line of JSON (no raw line breaks), keys sorted.
    static func line(_ dictionary: [String: Any]) -> Data {
        let cleaned = clean(dictionary)
        if JSONSerialization.isValidJSONObject(cleaned),
           let data = try? JSONSerialization.data(withJSONObject: cleaned, options: [.sortedKeys]) {
            return data
        }
        return Data("{\"error\":\"metadata could not be serialised\"}".utf8)
    }
}

/// Camera state for one frame, read on the capture queue while a capture is armed.
struct FrameMeta: Sendable {
    var exposureSeconds = 0.0
    var iso: Float = 0
    var lensPosition: Float = 0
    var whiteBalanceGains: [Float] = []
    var adjustingFocus = false
    var adjustingExposure = false
    var adjustingWhiteBalance = false
    var exposureTargetOffset: Float = 0
    /// The sample buffer's `{Exif}` attachment, when present.
    var exif: JSONObject?
    var yCbCrMatrix: String?
}

/// Writes the next N frames exactly as the decoder received them (every plane
/// with its row padding) plus metadata into one `.pbcap` file:
///
///     PBCAP1\n
///     {header JSON}\n
///     {frame JSON}\n<plane 0 bytes><plane 1 bytes>
///     ...
///
/// `crates/photon-benchmark/examples/pbcap_replay.rs` replays such a file
/// through the desktop decoder.
///
/// `record` runs on the capture queue. It copies the planes and does not keep
/// the pixel buffer (holding it would starve the capture pool). The file is
/// written on a utility queue after the last frame.
final class DiagnosticCapture: @unchecked Sendable {
    struct Summary: Sendable {
        let url: URL
        let bytes: Int64
        let frames: Int
        let requested: Int
    }

    typealias Completion = @Sendable (Result<Summary, Error>) -> Void

    /// `Documents/Diagnostics`, visible in Files and to `devicectl`.
    static var directory: URL {
        TransferStore.outputDirectory.appendingPathComponent("Diagnostics", isDirectory: true)
    }

    private let lock = NSLock()
    private let total: Int
    private let every: Int
    private var header: [String: Any]
    private let completion: Completion
    private var delivered = 0
    private var frames: [(json: Data, planes: Data)] = []
    private var closed = false
    private static let writer = DispatchQueue(label: "dev.photonbridge.receiver.diagnostic-capture", qos: .utility)

    /// - Parameters:
    ///   - frames: how many frames to keep.
    ///   - every: keep every n-th delivered frame (1 = consecutive).
    init(frames: Int, every: Int, header: JSONObject, completion: @escaping Completion) {
        total = max(1, frames)
        self.every = max(1, every)
        self.header = header.value
        self.completion = completion
        self.frames.reserveCapacity(total)
    }

    /// True until the last frame has been taken (or the capture was cut short).
    var isArmed: Bool {
        lock.withLock { !closed }
    }

    /// Copy one delivered frame. `outcome` is nil when the frame was not
    /// pushed through the decoder at all (`note` then says why).
    func record(pixelBuffer: CVPixelBuffer, timestamp: Double, meta: FrameMeta?, outcome: Result<FrameResult, DecodeError>?, note: String?, decodeMs: Double) {
        lock.lock()
        guard !closed else {
            lock.unlock()
            return
        }
        let ordinal = delivered
        delivered += 1
        guard ordinal % every == 0 else {
            lock.unlock()
            return
        }
        let index = frames.count
        lock.unlock()

        let (planes, bytes) = Self.copyPlanes(of: pixelBuffer)
        let format = CVPixelBufferGetPixelFormatType(pixelBuffer)
        var json: [String: Any] = [
            "i": index,
            "n": ordinal,
            "t": timestamp,
            "w": CVPixelBufferGetWidth(pixelBuffer),
            "h": CVPixelBufferGetHeight(pixelBuffer),
            "fourcc": Int(format),
            "fourcc_str": fourCCString(format),
            "fullRange": format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            "planes": planes,
            "decode_ms": decodeMs,
        ]
        if let meta {
            json["exposure_s"] = meta.exposureSeconds
            json["iso"] = meta.iso
            json["lens"] = meta.lensPosition
            json["wb"] = meta.whiteBalanceGains
            json["exposure_offset_ev"] = meta.exposureTargetOffset
            json["adjusting"] = ["focus": meta.adjustingFocus, "exposure": meta.adjustingExposure, "wb": meta.adjustingWhiteBalance]
            if let exif = meta.exif {
                json["exif"] = exif.value
            }
            if let matrix = meta.yCbCrMatrix {
                json["ycbcrMatrix"] = matrix
            }
        }
        switch outcome {
        case .success(let result):
            json["rc"] = 0
            json["error"] = ""
            json["result"] = [
                "locked": result.locked,
                "corners": result.corners.flatMap { [Double($0.x), Double($0.y)] },
                "tiles_ok": result.tilesOK,
                "tiles_total": result.tilesTotal,
                "new_symbols": result.newSymbols,
                "progress": result.progress,
                "state": Int(result.state.rawValue),
            ] as [String: Any]
        case .failure(let error):
            if case .rejected(let rc) = error {
                json["rc"] = Int(rc)
            } else {
                json["rc"] = -1000 // refused by the app before reaching the decoder
            }
            json["error"] = error.description
        case nil:
            json["rc"] = -1001 // not pushed
            json["error"] = note ?? "not pushed through the decoder"
        }
        let line = JSONObject.line(json)

        lock.lock()
        guard !closed else {
            lock.unlock()
            return
        }
        frames.append((line, bytes))
        let done = frames.count >= total
        if done {
            closed = true
        }
        lock.unlock()
        if done {
            write()
        }
    }

    /// Write whatever has been collected so far (used when the camera stops
    /// delivering frames before the capture is full). Does nothing once the
    /// capture has completed.
    func finishEarly() {
        let pending = lock.withLock { () -> Bool in
            guard !closed else { return false }
            closed = true
            return true
        }
        if pending {
            write()
        }
    }

    // MARK: Internals

    /// Every plane as `bytesPerRow * rows` bytes, padding included, so the
    /// strides are exactly what the decoder saw.
    private static func copyPlanes(of pixelBuffer: CVPixelBuffer) -> ([[String: Any]], Data) {
        guard CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly) == kCVReturnSuccess else {
            return ([], Data())
        }
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
        var regions: [(base: UnsafeRawPointer, stride: Int, rows: Int)] = []
        let count = CVPixelBufferGetPlaneCount(pixelBuffer)
        if count == 0 {
            if let base = CVPixelBufferGetBaseAddress(pixelBuffer) {
                regions.append((UnsafeRawPointer(base), CVPixelBufferGetBytesPerRow(pixelBuffer), CVPixelBufferGetHeight(pixelBuffer)))
            }
        } else {
            for plane in 0..<count {
                guard let base = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, plane) else { continue }
                regions.append((UnsafeRawPointer(base), CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, plane), CVPixelBufferGetHeightOfPlane(pixelBuffer, plane)))
            }
        }
        var data = Data(capacity: regions.reduce(0) { $0 + $1.stride * $1.rows })
        var description: [[String: Any]] = []
        for region in regions {
            let length = region.stride * region.rows
            data.append(region.base.assumingMemoryBound(to: UInt8.self), count: length)
            description.append(["stride": region.stride, "rows": region.rows, "bytes": length])
        }
        return (description, data)
    }

    private func write() {
        let (frames, header, delivered) = lock.withLock { () -> ([(json: Data, planes: Data)], JSONObject, Int) in
            let taken = self.frames
            self.frames = []
            return (taken, JSONObject(self.header), self.delivered)
        }
        let requested = total
        let every = every
        let completion = completion
        Self.writer.async {
            do {
                let directory = Self.directory
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                let stamp = DateFormatter()
                stamp.locale = Locale(identifier: "en_US_POSIX")
                stamp.dateFormat = "yyyyMMdd-HHmmss"
                let url = directory.appendingPathComponent("capture-\(stamp.string(from: Date())).pbcap")

                var head = header.value
                head["frames_requested"] = requested
                head["frames_captured"] = frames.count
                head["frames_delivered_while_armed"] = delivered
                head["every"] = every

                guard FileManager.default.createFile(atPath: url.path(percentEncoded: false), contents: nil) else {
                    throw CocoaError(.fileWriteUnknown)
                }
                let handle = try FileHandle(forWritingTo: url)
                defer { try? handle.close() }
                let newline = Data([0x0a])
                try handle.write(contentsOf: Data("PBCAP1\n".utf8))
                try handle.write(contentsOf: JSONObject.line(head))
                try handle.write(contentsOf: newline)
                var bytes = Int64(8)
                for frame in frames {
                    try handle.write(contentsOf: frame.json)
                    try handle.write(contentsOf: newline)
                    try handle.write(contentsOf: frame.planes)
                    bytes += Int64(frame.json.count + 1 + frame.planes.count)
                }
                try handle.synchronize()
                let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).flatMap { $0 }.map(Int64.init) ?? bytes
                completion(.success(Summary(url: url, bytes: size, frames: frames.count, requested: requested)))
            } catch {
                completion(.failure(error))
            }
        }
    }
}
