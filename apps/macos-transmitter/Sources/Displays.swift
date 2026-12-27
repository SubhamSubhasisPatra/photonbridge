import AppKit
import CoreGraphics

/// What the transmitter needs to know about one attached screen.
struct DisplayInfo: Identifiable, Hashable {
    let id: CGDirectDisplayID
    let name: String
    /// Backing-store pixels of the current mode: what a full-screen
    /// CAMetalLayer drawable has to be to get one texel per backing pixel.
    let pixelWidth: Int
    let pixelHeight: Int
    let pointWidth: Int
    let pointHeight: Int
    let scale: Double
    let refreshHz: Double
    let isBuiltin: Bool
    /// Physical panel resolution, when the display reports a native mode.
    let nativeWidth: Int?
    let nativeHeight: Int?

    /// IOKit `kDisplayModeNativeFlag` (IOGraphicsTypes.h).
    private static let nativeModeFlag: UInt32 = 0x0200_0000

    var is60Hz: Bool { abs(refreshHz - 60) < 0.5 }
    var fitsMinimumRegion: Bool { pixelWidth >= 640 && pixelHeight >= 360 }

    /// true: backing pixels are panel pixels. false: macOS (or the monitor)
    /// resamples the framebuffer. nil: the display does not say.
    var isPixelExact: Bool? {
        guard let nativeWidth, let nativeHeight else { return nil }
        return (nativeWidth == pixelWidth && nativeHeight == pixelHeight)
            || (nativeWidth == pixelHeight && nativeHeight == pixelWidth) // rotated
    }

    var refreshText: String {
        abs(refreshHz - refreshHz.rounded()) < 0.005
            ? String(format: "%.0f Hz", refreshHz)
            : String(format: "%.2f Hz", refreshHz)
    }

    var menuTitle: String {
        "\(name) — \(pixelWidth) × \(pixelHeight) px @ \(refreshText)\(isBuiltin ? " (built-in)" : "")"
    }

    var screen: NSScreen? {
        NSScreen.screens.first { DisplayInfo.displayID(of: $0) == id }
    }

    /// Display refreshes each data frame is held for, and the data rate that
    /// really results on this display.
    func hold(forDataFPS fps: Int) -> Int {
        max(1, Int((refreshHz / Double(max(fps, 1))).rounded()))
    }

    func effectiveFPS(forDataFPS fps: Int) -> Double {
        refreshHz / Double(hold(forDataFPS: fps))
    }

    static func displayID(of screen: NSScreen) -> CGDirectDisplayID? {
        (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value
    }

    static func all() -> [DisplayInfo] {
        NSScreen.screens.compactMap { screen in
            guard let id = displayID(of: screen) else { return nil }
            let backing = screen.convertRectToBacking(screen.frame).size
            let mode = CGDisplayCopyDisplayMode(id)

            var refresh = mode?.refreshRate ?? 0
            if refresh <= 0 { refresh = Double(screen.maximumFramesPerSecond) }
            if refresh <= 0 { refresh = 60 }

            var native: (Int, Int)?
            let options = [kCGDisplayShowDuplicateLowResolutionModes as String: true] as CFDictionary
            if let modes = CGDisplayCopyAllDisplayModes(id, options) as? [CGDisplayMode] {
                for candidate in modes where candidate.ioFlags & nativeModeFlag != 0 {
                    if native == nil || candidate.pixelWidth > native!.0 {
                        native = (candidate.pixelWidth, candidate.pixelHeight)
                    }
                }
            }

            return DisplayInfo(
                id: id,
                name: screen.localizedName,
                pixelWidth: Int(backing.width.rounded()),
                pixelHeight: Int(backing.height.rounded()),
                pointWidth: Int(screen.frame.width.rounded()),
                pointHeight: Int(screen.frame.height.rounded()),
                scale: Double(screen.backingScaleFactor),
                refreshHz: refresh,
                isBuiltin: CGDisplayIsBuiltin(id) != 0,
                nativeWidth: native?.0,
                nativeHeight: native?.1
            )
        }
    }

    /// An external screen if there is one, otherwise the first screen.
    static func preferred(in displays: [DisplayInfo]) -> DisplayInfo? {
        displays.first { !$0.isBuiltin } ?? displays.first
    }
}
