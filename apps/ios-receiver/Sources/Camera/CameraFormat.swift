import AVFoundation
import Foundation

struct FrameRateRange: Sendable, Hashable {
    let min: Double
    let max: Double
}

/// A value-type description of one `AVCaptureDevice.Format`, read at run time
/// from the actual device. Nothing in here is assumed.
struct FormatInfo: Sendable, Hashable, Identifiable {
    /// Index in `device.formats`.
    let id: Int
    let width: Int
    let height: Int
    let frameRateRanges: [FrameRateRange]
    /// Horizontal field of view in degrees.
    let fieldOfView: Float
    let isBinned: Bool
    let pixelFormat: OSType
    let isHDRSupported: Bool
    let minISO: Float
    let maxISO: Float
    let minExposureSeconds: Double
    let maxExposureSeconds: Double
    let isMultiCamSupported: Bool

    static let fourCC420f: OSType = kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
    static let fourCC420v: OSType = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange

    var area: Int { width * height }
    var maxFrameRate: Double { frameRateRanges.map(\.max).max() ?? 0 }
    var minFrameRate: Double { frameRateRanges.map(\.min).min() ?? 0 }
    var is16x9: Bool { abs(Double(width) / Double(max(height, 1)) - 16.0 / 9.0) < 0.01 }
    var dimensionsText: String { "\(width)×\(height)" }
    var pixelFormatName: String { fourCCString(pixelFormat) }

    var pixelFormatDescription: String {
        switch pixelFormat {
        case Self.fourCC420f: "420f · 8-bit full range"
        case Self.fourCC420v: "420v · 8-bit video range"
        case kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange: "x420 · 10-bit video range"
        case kCVPixelFormatType_420YpCbCr10BiPlanarFullRange: "xf20 · 10-bit full range"
        case kCVPixelFormatType_422YpCbCr10BiPlanarVideoRange: "x422 · 10-bit 4:2:2"
        default: pixelFormatName
        }
    }

    var frameRateText: String {
        frameRateRanges.map { r in
            r.min == r.max ? "\(Self.fps(r.max)) fps" : "\(Self.fps(r.min))–\(Self.fps(r.max)) fps"
        }.joined(separator: ", ")
    }

    func supports(fps: Double) -> Bool {
        frameRateRanges.contains { $0.min - 0.01 <= fps && fps <= $0.max + 0.01 }
    }

    static func fps(_ value: Double) -> String {
        value == value.rounded() ? String(Int(value)) : String(format: "%.2f", value)
    }

    /// One line per format, for recording what a real phone reports.
    var reportLine: String {
        String(format: "#%d  %@  %@  FOV %.1f°  %@  %@%@  ISO %.0f–%.0f  shutter 1/%.0f–1/%.1f s",
               id, dimensionsText, frameRateText, fieldOfView, isBinned ? "binned" : "unbinned",
               pixelFormatName, isHDRSupported ? "  videoHDR" : "",
               minISO, maxISO, 1 / max(minExposureSeconds, 1e-9), 1 / max(maxExposureSeconds, 1e-9))
    }
}

extension FormatInfo {
    init(index: Int, format: AVCaptureDevice.Format) {
        let dims = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
        id = index
        width = Int(dims.width)
        height = Int(dims.height)
        frameRateRanges = format.videoSupportedFrameRateRanges.map { FrameRateRange(min: $0.minFrameRate, max: $0.maxFrameRate) }
        fieldOfView = format.videoFieldOfView
        isBinned = format.isVideoBinned
        pixelFormat = CMFormatDescriptionGetMediaSubType(format.formatDescription)
        isHDRSupported = format.isVideoHDRSupported
        minISO = format.minISO
        maxISO = format.maxISO
        minExposureSeconds = format.minExposureDuration.seconds
        maxExposureSeconds = format.maxExposureDuration.seconds
        isMultiCamSupported = format.isMultiCamSupported
    }
}

enum ResolutionLimit: Int, Sendable, CaseIterable, Identifiable {
    case uhd4K = 2160
    case fullHD = 1080

    var id: Int { rawValue }
    var maxWidth: Int { self == .uhd4K ? 3840 : 1920 }
    var title: String { self == .uhd4K ? "4K" : "1080p" }
}

struct FormatChoice: Sendable, Equatable {
    let format: FormatInfo
    /// Frame rate that will actually be set (may be below the target).
    let fps: Double
    /// Human-readable explanation whenever the request could not be met.
    let note: String?
}

/// Picks a capture format from what the device reports. The frame-rate
/// target wins over size: 120 fps at 1080p is preferred to 60 fps at 4K when
/// the user asked for 120. Never assumes a format (such as 4K120) exists.
///
/// Only 8-bit 4:2:0 bi-planar formats are considered (420f, else 420v): those
/// are what the decoder reads. If the camera reports neither, there is no
/// choice and the caller reports a failure; nothing is assumed to convert.
enum FormatSelector {
    static func choose(from all: [FormatInfo], targetFPS: Double, limit: ResolutionLimit) -> FormatChoice? {
        var notes: [String] = []
        var pool = all.filter { $0.pixelFormat == FormatInfo.fourCC420f }
        if pool.isEmpty {
            pool = all.filter { $0.pixelFormat == FormatInfo.fourCC420v }
            if !pool.isEmpty {
                notes.append("No 420f format reported; using a 420v format.")
            }
        }
        guard !pool.isEmpty else { return nil }

        let fitting = pool.filter { $0.height <= limit.rawValue && $0.width <= limit.maxWidth }
        if !fitting.isEmpty {
            pool = fitting
        }
        let wide = pool.filter(\.is16x9)
        if !wide.isEmpty {
            pool = wide
        }

        if let best = pool.filter({ $0.supports(fps: targetFPS) }).min(by: isBetter) {
            if let larger = pool.filter({ $0.area > best.area }).max(by: { ($0.area, $0.maxFrameRate) < ($1.area, $1.maxFrameRate) }) {
                notes.append("\(larger.dimensionsText) is offered up to \(FormatInfo.fps(larger.maxFrameRate)) fps on this device, so \(FormatInfo.fps(targetFPS)) fps runs at \(best.dimensionsText).")
            }
            return FormatChoice(format: best, fps: targetFPS, note: notes.isEmpty ? nil : notes.joined(separator: " "))
        }

        let top = pool.map(\.maxFrameRate).max() ?? 0
        guard let fallback = pool.filter({ $0.maxFrameRate == top }).min(by: isBetter) else { return nil }
        let fps = min(top, targetFPS)
        notes.append("No format reaches \(FormatInfo.fps(targetFPS)) fps; using \(fallback.dimensionsText) at \(FormatInfo.fps(fps)) fps.")
        return FormatChoice(format: fallback, fps: fps, note: notes.joined(separator: " "))
    }

    /// Larger first; then the widest field of view (the full sensor rather
    /// than a cropped readout), no sensor video-HDR, unbinned, the tightest
    /// frame-rate ceiling, and finally device order.
    private static func isBetter(_ a: FormatInfo, _ b: FormatInfo) -> Bool {
        if a.area != b.area { return a.area > b.area }
        // Half a degree apart or more is a different crop, not rounding.
        if abs(a.fieldOfView - b.fieldOfView) >= 0.5 { return a.fieldOfView > b.fieldOfView }
        if a.isHDRSupported != b.isHDRSupported { return !a.isHDRSupported }
        if a.isBinned != b.isBinned { return !a.isBinned }
        if a.maxFrameRate != b.maxFrameRate { return a.maxFrameRate < b.maxFrameRate }
        return a.id < b.id
    }
}

// MARK: - Control state shared between the capture controller and the UI

enum ExposureSetting: String, Sendable, CaseIterable, Identifiable {
    case auto, manual
    var id: String { rawValue }
}

enum FocusSetting: String, Sendable, CaseIterable, Identifiable {
    case continuous, locked, manual
    var id: String { rawValue }
}

struct CameraControls: Sendable, Equatable {
    var exposure: ExposureSetting = .auto
    /// Manual shutter time in seconds.
    var shutterSeconds: Double = CameraControls.autoTuneShutterSeconds
    var iso: Float = 100
    var focus: FocusSetting = .continuous
    /// 0 (nearest) ... 1 (farthest). Not a distance.
    var lensPosition: Float = 0.5
    var whiteBalanceLocked = false
    var geometricDistortionCorrection = true
    /// True while the current settings were applied by auto-tune rather than by hand.
    var setByAutoTune = false

    static let shutterPresets: [Int] = [250, 500, 1000, 2000]
    /// Short enough to freeze hand shake, long enough to average the
    /// backlight flicker (PWM dimming at a few hundred hertz) of most panels.
    static let autoTuneShutterSeconds = 1.0 / 250.0
    /// Exposure compensation while exposure is automatic: a bright screen in
    /// a dark room must not clip, the decoder needs the white level intact.
    static let autoExposureBias: Float = -0.7
}

/// What the device says it can do with the active format.
struct CameraCapabilities: Sendable, Equatable {
    var minISO: Float = 0
    var maxISO: Float = 0
    var minExposureSeconds: Double = 0
    var maxExposureSeconds: Double = 0
    var supportsCustomExposure = false
    var supportsContinuousAutoFocus = false
    var supportsLensPosition = false
    var supportsFocusLock = false
    var supportsWhiteBalanceLock = false
    var supportsGeometricDistortionCorrection = false
    /// Millimetres, or nil when the device does not report it (-1).
    var minimumFocusDistanceMM: Int?
}

/// Values the device is currently using, polled a few times per second.
struct CameraLive: Sendable, Equatable {
    var iso: Float = 0
    var exposureSeconds: Double = 0
    var lensPosition: Float = 0
    var isAdjustingFocus = false
    var isAdjustingExposure = false
    var isAdjustingWhiteBalance = false
}

struct ActiveFormat: Sendable, Equatable {
    var format: FormatInfo
    var fps: Double
    var targetFPS: Double
    var videoHDREnabled: Bool
    var autoFrameRateEnabled: Bool
    var geometricDistortionCorrectionEnabled: Bool
    var colorSpace: String
    /// Pixel format requested from the video data output (420f, else 420v).
    /// What actually arrives is reported per frame in `CaptureStats.delivered`.
    var outputPixelFormat: String
    var stabilization: String

    var summary: String {
        "\(format.dimensionsText) @ \(FormatInfo.fps(fps)) fps"
    }
}

enum CameraState: Sendable, Equatable {
    case idle
    case unavailable
    case denied
    case starting
    case running
    case interrupted(String)
    case failed(String)
}

struct CapturePreferences: Sendable, Equatable {
    /// 60 fps at 4K is the tested default; 120 fps costs heat and exposure
    /// time and nothing in the protocol needs it.
    var targetFPS: Int = CapturePreferences.defaultFrameRate
    var resolutionLimit: ResolutionLimit = .uhd4K

    static let frameRateOptions = [120, 60, 30]
    static let defaultFrameRate = 60
}

enum ControlCommand: Sendable {
    case exposureAuto
    /// `iso == nil`: derive it from the current auto-exposure values so the
    /// image keeps its brightness at the new shutter time.
    case exposureManual(shutterSeconds: Double, iso: Float?)
    /// Slider movement; applied without echoing the state back to the UI.
    case isoSlider(Float)
    case focusContinuous
    case focusLockCurrent
    case focusManual(Float)
    case whiteBalanceAuto
    case whiteBalanceLock
    case geometricDistortionCorrection(Bool)
    case allAuto
}
