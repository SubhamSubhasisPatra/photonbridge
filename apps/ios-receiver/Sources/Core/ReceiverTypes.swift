import CoreGraphics
import Foundation

/// Mirrors `PB_RX_*` in photon.h.
enum ReceiverState: UInt8, Sendable {
    case searching = 0
    case receiving = 1
    /// Only ever reported after every file's SHA-256 has been verified.
    case complete = 2
    /// The object was reassembled but verification or extraction failed.
    case failed = 3

    var isFinal: Bool { self == .complete || self == .failed }
}

/// Per-frame report from the decoder (`PbRxFrame`).
struct FrameResult: Sendable, Equatable {
    var locked = false
    /// Finder centres in buffer pixels: TL, TR, BR, BL.
    var corners: [CGPoint] = []
    var tilesOK = 0
    var tilesTotal = 0
    var newSymbols = 0
    /// Share of the needed fountain symbols already held. Real progress.
    var progress: Float = 0
    var state: ReceiverState = .searching
}

/// Cumulative statistics from the decoder (`PbRxStatus`).
struct ReceiverStatus: Sendable, Equatable {
    var framesSeen: UInt64 = 0
    var framesLocked: UInt64 = 0
    var framesWithData: UInt64 = 0
    var tilesOK: UInt64 = 0
    var tilesFailed: UInt64 = 0
    var packetsDuplicate: UInt64 = 0
    var symbolsReceived: UInt64 = 0
    var symbolsNeeded: UInt64 = 0
    var objectLength: UInt64 = 0
    var correctedBytes: UInt64 = 0
    var codedBytes: UInt64 = 0
    var displayFramesSeen: UInt64 = 0
    var fileBytes: UInt64 = 0
    var testTilesOK: UInt64 = 0
    var testTilesBad: UInt64 = 0
    var testBytes: UInt64 = 0
    var transferSeconds: Double = 0
    var verifySeconds: Double = 0
    /// Archive bits per second. 0 until the transfer is complete and verified.
    var transportBitsPerSecond: Double = 0
    /// Verified file bits per second. 0 until the transfer is complete and verified.
    var goodputBitsPerSecond: Double = 0
    var displayFrameLoss: Double = 0
    var channelByteErrorRate: Double = 0
    var progress: Float = 0
    /// Camera pixels per display pixel in the latest locked frame.
    var scale: Float = 0
    var sessionID: UInt32 = 0
    var files: UInt32 = 0
    var state: ReceiverState = .searching
    var hasDescriptor = false
    var cellPx: UInt8 = 0
    var modulePx: UInt8 = 0
    var modulation: UInt8 = 0
    var rsParity: UInt8 = 0

    /// The header has no explicit flag; verified or mismatching test tiles
    /// only ever appear in channel-measurement mode.
    var isTestPattern: Bool { testTilesOK + testTilesBad > 0 }

    var tileSuccessRate: Double? {
        let n = tilesOK + tilesFailed
        return n > 0 ? Double(tilesOK) / Double(n) : nil
    }

    var sessionHex: String { String(format: "%08x", sessionID) }

    /// Camera pixels per data cell in the latest locked frame, or nil before
    /// the first lock. The decoder needs about 3.5 or more.
    var pixelsPerCell: Float? {
        guard hasDescriptor, cellPx > 0, scale > 0 else { return nil }
        return scale * Float(cellPx)
    }

    /// Names follow `photon_protocol::Modulation`.
    var modulationName: String {
        switch modulation {
        case 0: "black/white, 1 bit/cell"
        case 1: "4 greys, 2 bits/cell"
        case 2: "8 greys, 3 bits/cell"
        case 3: "16 greys, 4 bits/cell"
        case 4: "8 colours, 3 bits/cell"
        case 5: "64 colours, 6 bits/cell"
        default: "modulation \(modulation)"
        }
    }
}

/// What the UI needs from one processed frame.
struct FrameUpdate: Sendable, Equatable {
    var locked = false
    /// Finder centres normalised to 0...1 of the unrotated capture buffer
    /// (TL, TR, BR, BL), i.e. AVFoundation "capture device points".
    var corners: [CGPoint] = []
    var tilesOK = 0
    var tilesTotal = 0
    var progress: Float = 0
    var state: ReceiverState = .searching
    var bufferWidth = 0
    var bufferHeight = 0
    /// FourCC and plane count of the buffer this update was decoded from
    /// (0 for the debug BGRA paths).
    var pixelFormat: OSType = 0
    var planeCount = 0
    /// Tiles keep decoding but the decoder stays in `searching`: every packet
    /// belongs to a transfer that was already received and verified.
    var alreadyReceived = false
}

/// What the camera actually handed over in the most recent frame, read from
/// the buffer itself (not from the requested settings).
struct DeliveredBuffer: Sendable, Equatable {
    var width = 0
    var height = 0
    var pixelFormat: OSType = 0
    var planeCount = 0

    var isKnown: Bool { width > 0 && height > 0 }
    /// e.g. "3840x2160 420f".
    var summary: String {
        guard isKnown else { return "no frames yet" }
        return "\(width)x\(height) \(pixelFormat == 0 ? "BGRA" : fourCCString(pixelFormat))"
    }
}

/// Camera pixels per data cell below which tiles stop decoding in practice.
enum CellDensity {
    static let minimumPixelsPerCell: Float = 3.5
}

/// Capture-side measurements made by the app (not by the decoder).
struct CaptureStats: Sendable, Equatable {
    /// Frames delivered by the camera per second (1 s window).
    var captureFPS = 0.0
    /// Frames actually pushed through the decoder per second (1 s window).
    var decodeFPS = 0.0
    /// Mean / worst wall-clock time inside `pb_rx_push_*` over the window.
    var msPerFrame = 0.0
    var msPerFrameMax = 0.0
    var framesDelivered: UInt64 = 0
    /// Frames AVFoundation dropped before delivery (late or out of buffers).
    var framesDropped: UInt64 = 0
    var framesRejected: UInt64 = 0
    var lastDropReason = ""
    var lastError = ""
    /// Verified test-pattern payload bytes per second over the last ~2 s.
    var testBytesPerSecond = 0.0
    /// The last buffer delivered, decoded or not.
    var delivered = DeliveredBuffer()
}

/// Anything frames can be pushed into; lets the self-test drive either the
/// app's live engine or a private decoder.
protocol FrameSink: AnyObject {
    func pushBGRA(_ data: UnsafeRawPointer, stride: Int, width: Int, height: Int, timestamp: Double) -> FrameResult?
    func statusSnapshot() -> ReceiverStatus
    func outputDirectoryPath() -> String
    func statusMessage() -> String
}
