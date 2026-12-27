#if DEBUG
import CoreGraphics
import Foundation
import PhotonCore
import UIKit
import os

/// Debug-only helpers: a link check, still-image decoding, and a loopback
/// self-test that runs a real transfer through the C interface without a
/// camera. None of this is compiled into release builds.
enum DebugTools {
    static let log = Logger(subsystem: "dev.photonbridge.receiver", category: "debug")

    /// Proves the Rust core is linked and callable: version string, then
    /// create / status / free of a receiver.
    @discardableResult
    static func logLinkCheck() -> String {
        let version = PhotonDecoder.coreVersion
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("pb-linkcheck", isDirectory: true)
        var line = "PhotonCore: \(version); profiles \(pb_profile_count())"
        if let decoder = PhotonDecoder(outputDirectory: scratch, equalize: true) {
            let status = decoder.statusSnapshot()
            line += "; pb_rx_create ok, state \(status.state.rawValue), frames \(status.framesSeen)"
        } else {
            line += "; pb_rx_create FAILED"
        }
        log.notice("\(line, privacy: .public)")
        print("LINKCHECK \(line)")
        return line
    }

    /// Decode encoded image files to BGRA and push them through the sink.
    static func decode(images: [Data], sink: FrameSink) -> String {
        var lines: [String] = []
        for (index, data) in images.enumerated() {
            guard let bitmap = BGRABitmap(imageData: data) else {
                lines.append("#\(index + 1): not a readable image")
                continue
            }
            let result = bitmap.withBytes { pointer in
                sink.pushBGRA(pointer, stride: bitmap.stride, width: bitmap.width, height: bitmap.height, timestamp: Double(index) / 30.0)
            }
            guard let result else {
                lines.append("#\(index + 1): \(bitmap.width)×\(bitmap.height) not accepted (transfer already finished?)")
                continue
            }
            lines.append("#\(index + 1): \(bitmap.width)×\(bitmap.height) \(result.locked ? "locked" : "no lock"), tiles \(result.tilesOK)/\(result.tilesTotal), +\(result.newSymbols) symbols")
            if result.state.isFinal {
                break
            }
        }
        let status = sink.statusSnapshot()
        var tail = "state \(status.state.rawValue), symbols \(status.symbolsReceived)/\(status.symbolsNeeded)"
        if status.isTestPattern {
            tail += ", test tiles ok \(status.testTilesOK) bad \(status.testTilesBad)"
        }
        lines.append(tail)
        return lines.joined(separator: "\n")
    }
}

/// An image drawn (with its orientation applied) into packed BGRA memory.
struct BGRABitmap {
    let width: Int
    let height: Int
    let stride: Int
    private let storage: UnsafeMutableRawPointer

    /// Largest image handed to the decoder; bigger ones are scaled down.
    static let maxPixels = 50_000_000

    init?(imageData: Data) {
        guard let image = UIImage(data: imageData), let cg = image.cgImage else { return nil }
        let upright = image.imageOrientation
        let swaps = upright == .left || upright == .right || upright == .leftMirrored || upright == .rightMirrored
        var w = swaps ? cg.height : cg.width
        var h = swaps ? cg.width : cg.height
        guard w > 1, h > 1 else { return nil }
        if w * h > Self.maxPixels {
            let s = (Double(Self.maxPixels) / Double(w * h)).squareRoot()
            w = max(2, Int(Double(w) * s))
            h = max(2, Int(Double(h) * s))
        }
        let rowBytes = w * 4
        let memory = UnsafeMutableRawPointer.allocate(byteCount: rowBytes * h, alignment: 64)
        let info = CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue // B, G, R, X in memory
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: memory, width: w, height: h, bitsPerComponent: 8, bytesPerRow: rowBytes, space: space, bitmapInfo: info)
        else {
            memory.deallocate()
            return nil
        }
        context.interpolationQuality = .high
        // UIKit drawing applies the EXIF orientation; flip to its top-left origin first.
        context.translateBy(x: 0, y: CGFloat(h))
        context.scaleBy(x: 1, y: -1)
        UIGraphicsPushContext(context)
        image.draw(in: CGRect(x: 0, y: 0, width: w, height: h))
        UIGraphicsPopContext()
        width = w
        height = h
        stride = rowBytes
        storage = memory
    }

    /// Hands the pixels to `body` once and releases them afterwards.
    func withBytes<T>(_ body: (UnsafeRawPointer) -> T) -> T {
        defer { storage.deallocate() }
        return body(UnsafeRawPointer(storage))
    }
}

/// Files -> coded frames -> (pixels fed straight back) -> files, entirely
/// through photon.h. The transmitter half of the core is linked into the iOS
/// library too, which makes a camera-free end-to-end check possible.
enum LoopbackSelfTest {
    enum Kind: Sendable {
        /// A small directory tree; passes when the decoder reports
        /// `complete` and every received file matches its source byte for byte.
        case files
        /// Channel-measurement tiles; passes when test tiles verify.
        case testPattern
    }

    struct Report: Sendable {
        var passed: Bool
        var summary: String
    }

    /// One rendered channel-measurement frame as tightly packed BGRA
    /// (`width * 4` bytes per row), for tests that build their own buffers.
    static func renderTestPatternFrame(seq: UInt32, profile: String = "balanced", width: UInt32 = 1920, height: UInt32 = 1080) -> (bgra: [UInt8], width: Int, height: Int)? {
        var errorText = [CChar](repeating: 0, count: 256)
        guard let tx = profile.withCString({ pb_tx_create_test($0, width, height, -1, true, &errorText, 256) }) else { return nil }
        defer { pb_tx_free(tx) }
        var info = PbTxInfo()
        pb_tx_info(tx, &info)
        let w = Int(info.width), h = Int(info.height)
        var pixels = [UInt8](repeating: 0, count: w * 4 * h)
        let rc = pixels.withUnsafeMutableBufferPointer { pb_tx_render(tx, seq, $0.baseAddress, $0.count, w * 4) }
        return rc == 0 ? (pixels, w, h) : nil
    }

    static func run(kind: Kind, sink: FrameSink, profile: String = "balanced", width: UInt32 = 1920, height: UInt32 = 1080) -> Report {
        let fm = FileManager.default
        let base = fm.temporaryDirectory.appendingPathComponent("pb-selftest-\(UUID().uuidString)", isDirectory: true)
        defer { try? fm.removeItem(at: base) }

        var sources: [String: Data] = [:]
        let errorCapacity = 256
        var errorText = [CChar](repeating: 0, count: errorCapacity)
        let tx: OpaquePointer?
        switch kind {
        case .files:
            let root = base.appendingPathComponent("selftest", isDirectory: true)
            do {
                try fm.createDirectory(at: root.appendingPathComponent("docs", isDirectory: true), withIntermediateDirectories: true)
                var blob = Data(count: 160_000)
                blob.withUnsafeMutableBytes { raw in
                    let bytes = raw.bindMemory(to: UInt8.self)
                    var x: UInt32 = 0x2545_F491
                    for i in bytes.indices {
                        x ^= x << 13
                        x ^= x >> 17
                        x ^= x << 5
                        bytes[i] = UInt8(truncatingIfNeeded: x >> 8)
                    }
                }
                sources["selftest/blob.bin"] = blob
                sources["selftest/hello.txt"] = Data("PhotonBridge loopback self-test\n".utf8)
                sources["selftest/docs/notes.md"] = Data(String(repeating: "# notes\nfn main() {}\n", count: 2000).utf8)
                for (path, data) in sources {
                    try data.write(to: base.appendingPathComponent(path))
                }
            } catch {
                return Report(passed: false, summary: "could not write the source files: \(error.localizedDescription)")
            }
            tx = root.withUnsafeFileSystemRepresentation { path -> OpaquePointer? in
                var paths: [UnsafePointer<CChar>?] = [path]
                return profile.withCString { pb_tx_create(&paths, 1, $0, width, height, -1, true, &errorText, errorCapacity) }
            }
        case .testPattern:
            tx = profile.withCString { pb_tx_create_test($0, width, height, -1, true, &errorText, errorCapacity) }
        }
        guard let tx else {
            let message = String(decoding: errorText.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
            return Report(passed: false, summary: "pb_tx_create failed: \(message)")
        }
        defer { pb_tx_free(tx) }

        var info = PbTxInfo()
        pb_tx_info(tx, &info)
        let w = Int(info.width), h = Int(info.height)
        let stride = w * 4 + 64 // deliberately padded rows
        let length = stride * h
        let pixels = UnsafeMutablePointer<UInt8>.allocate(capacity: length)
        defer { pixels.deallocate() }

        let limit: UInt32 = kind == .files ? UInt32(min(info.frames_per_pass * 4 + 60, 3000)) : 90
        var frames: UInt32 = 0
        var last = FrameResult()
        let started = Date()
        for seq in 0..<limit {
            guard pb_tx_render(tx, seq, pixels, length, stride) == 0 else {
                return Report(passed: false, summary: "pb_tx_render failed at frame \(seq)")
            }
            guard let result = sink.pushBGRA(pixels, stride: stride, width: w, height: h, timestamp: Double(seq) / 60.0) else {
                return Report(passed: false, summary: "the receiver refused frame \(seq)")
            }
            frames = seq + 1
            last = result
            guard result.locked else {
                return Report(passed: false, summary: "no lock on synthetic frame \(seq)")
            }
            if result.state.isFinal {
                break
            }
        }
        let elapsed = Date().timeIntervalSince(started)
        let status = sink.statusSnapshot()
        let timing = String(format: "%d frames %d×%d in %.2f s (%.1f ms/frame incl. render)", frames, w, h, elapsed, elapsed * 1000 / Double(max(frames, 1)))

        switch kind {
        case .testPattern:
            let ok = status.testTilesOK > 0 && status.testTilesBad == 0 && status.testBytes > 0
            return Report(passed: ok, summary: "test pattern: \(status.testTilesOK) tiles verified, \(status.testTilesBad) bad, \(status.testBytes) bytes; \(timing)")
        case .files:
            guard last.state == .complete else {
                return Report(passed: false, summary: "state \(last.state.rawValue) after \(frames) frames (\(sink.statusMessage())); \(timing)")
            }
            guard status.sessionID == info.session_id, status.files == info.files, status.fileBytes == info.file_bytes else {
                return Report(passed: false, summary: "status mismatch: files \(status.files)/\(info.files), bytes \(status.fileBytes)/\(info.file_bytes)")
            }
            let output = URL(fileURLWithPath: sink.outputDirectoryPath(), isDirectory: true)
            for (path, data) in sources {
                guard let received = try? Data(contentsOf: output.appendingPathComponent(path)), received == data else {
                    return Report(passed: false, summary: "\(path) differs from its source in \(output.lastPathComponent)")
                }
            }
            return Report(passed: true, summary: "\(status.files) files, \(status.fileBytes) bytes verified byte-for-byte in \(output.lastPathComponent); \(timing)")
        }
    }
}
#endif
