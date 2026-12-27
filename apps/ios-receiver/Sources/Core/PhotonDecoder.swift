import CoreVideo
import Foundation
import PhotonCore

enum DecodeError: Error, Sendable, CustomStringConvertible {
    case unsupportedPixelFormat(OSType)
    case lockFailed(CVReturn)
    case missingPlanes
    case rejected(Int32)

    var description: String {
        switch self {
        case .unsupportedPixelFormat(let f): "unsupported pixel format \(fourCCString(f))"
        case .lockFailed(let r): "could not lock the pixel buffer (\(r))"
        case .missingPlanes: "pixel buffer has no Y/CbCr planes"
        case .rejected(let rc): "decoder rejected the frame (\(rc))"
        }
    }
}

func fourCCString(_ code: OSType) -> String {
    let bytes = [UInt8(code >> 24 & 0xff), UInt8(code >> 16 & 0xff), UInt8(code >> 8 & 0xff), UInt8(code & 0xff)]
    if bytes.allSatisfy({ $0 >= 0x20 && $0 < 0x7f }) {
        return String(decoding: bytes, as: UTF8.self)
    }
    return String(format: "0x%08x", code)
}

/// Thin Swift wrapper over the receiver half of photon.h. All detection,
/// demodulation, error correction, fountain decoding and SHA-256 verification
/// happens in Rust behind these calls.
///
/// The Rust side guards the session with a mutex, so the handle may be used
/// from any thread; `push` is synchronous and CPU-heavy and must stay off the
/// main thread.
final class PhotonDecoder: @unchecked Sendable, FrameSink {
    private let handle: OpaquePointer
    let equalize: Bool

    static var coreVersion: String { String(cString: pb_version()) }

    init?(outputDirectory: URL, equalize: Bool) {
        let created = outputDirectory.withUnsafeFileSystemRepresentation { path -> OpaquePointer? in
            guard let path else { return nil }
            return pb_rx_create(path, equalize)
        }
        guard let created else { return nil }
        handle = created
        self.equalize = equalize
    }

    deinit {
        pb_rx_free(handle)
    }

    /// Feed the two planes of a 420f / 420v pixel buffer straight to the
    /// decoder: no copy, no colour conversion.
    func push(pixelBuffer: CVPixelBuffer, timestamp: Double) -> Result<FrameResult, DecodeError> {
        let format = CVPixelBufferGetPixelFormatType(pixelBuffer)
        let fullRange: Bool
        switch format {
        case kCVPixelFormatType_420YpCbCr8BiPlanarFullRange: fullRange = true
        case kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange: fullRange = false
        default: return .failure(.unsupportedPixelFormat(format))
        }
        let locked = CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        guard locked == kCVReturnSuccess else { return .failure(.lockFailed(locked)) }
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
        guard CVPixelBufferGetPlaneCount(pixelBuffer) >= 2,
              let y = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, 0),
              let cbcr = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, 1)
        else { return .failure(.missingPlanes) }
        var out = PbRxFrame()
        let rc = pb_rx_push_nv12(
            handle,
            y.assumingMemoryBound(to: UInt8.self), CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, 0),
            cbcr.assumingMemoryBound(to: UInt8.self), CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, 1),
            UInt32(CVPixelBufferGetWidth(pixelBuffer)), UInt32(CVPixelBufferGetHeight(pixelBuffer)),
            fullRange, timestamp, &out)
        guard rc == 0 else { return .failure(.rejected(rc)) }
        return .success(Self.convert(out))
    }

    /// Feed one packed BGRA frame (debug still images and the self-test).
    func pushBGRA(_ data: UnsafeRawPointer, stride: Int, width: Int, height: Int, timestamp: Double) -> FrameResult? {
        var out = PbRxFrame()
        let rc = pb_rx_push_bgra(handle, data.assumingMemoryBound(to: UInt8.self), stride, UInt32(width), UInt32(height), timestamp, &out)
        return rc == 0 ? Self.convert(out) : nil
    }

    func statusSnapshot() -> ReceiverStatus {
        var s = PbRxStatus()
        pb_rx_status(handle, &s)
        return ReceiverStatus(
            framesSeen: s.frames_seen, framesLocked: s.frames_locked, framesWithData: s.frames_with_data,
            tilesOK: s.tiles_ok, tilesFailed: s.tiles_failed, packetsDuplicate: s.packets_duplicate,
            symbolsReceived: s.symbols_received, symbolsNeeded: s.symbols_needed, objectLength: s.object_len,
            correctedBytes: s.corrected_bytes, codedBytes: s.coded_bytes, displayFramesSeen: s.display_frames_seen,
            fileBytes: s.file_bytes, testTilesOK: s.test_tiles_ok, testTilesBad: s.test_tiles_bad, testBytes: s.test_bytes,
            transferSeconds: s.transfer_seconds, verifySeconds: s.verify_seconds,
            transportBitsPerSecond: s.transport_bps, goodputBitsPerSecond: s.goodput_bps,
            displayFrameLoss: s.display_frame_loss, channelByteErrorRate: s.channel_byte_error_rate,
            progress: s.progress, scale: s.scale, sessionID: s.session_id, files: s.files,
            state: ReceiverState(rawValue: s.state) ?? .failed, hasDescriptor: s.has_descriptor != 0,
            cellPx: s.cell_px, modulePx: s.module_px, modulation: s.modulation, rsParity: s.rs_parity)
    }

    /// Directory the completed transfer was written to ("" until complete).
    func outputDirectoryPath() -> String {
        readString { pb_rx_output_dir(handle, $0, $1) }
    }

    func statusMessage() -> String {
        readString { pb_rx_message(handle, $0, $1) }
    }

    func reset() {
        pb_rx_reset(handle)
    }

    private func readString(_ call: (UnsafeMutablePointer<CChar>, Int) -> Int) -> String {
        var capacity = 1024
        while true {
            var buffer = [CChar](repeating: 0, count: capacity)
            let needed = buffer.withUnsafeMutableBufferPointer { call($0.baseAddress!, $0.count) }
            if needed < capacity {
                return buffer.withUnsafeBufferPointer { String(cString: $0.baseAddress!) }
            }
            capacity = needed + 1
        }
    }

    private static func convert(_ f: PbRxFrame) -> FrameResult {
        let c = withUnsafeBytes(of: f.corners) { Array($0.bindMemory(to: Float.self)) }
        var corners: [CGPoint] = []
        corners.reserveCapacity(4)
        for i in 0..<4 {
            corners.append(CGPoint(x: CGFloat(c[i * 2]), y: CGFloat(c[i * 2 + 1])))
        }
        return FrameResult(
            locked: f.locked != 0, corners: corners, tilesOK: Int(f.tiles_ok), tilesTotal: Int(f.tiles_total),
            newSymbols: Int(f.new_symbols), progress: f.progress, state: ReceiverState(rawValue: f.state) ?? .failed)
    }
}
