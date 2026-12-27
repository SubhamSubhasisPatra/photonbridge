import AppKit
import IOKit.pwr_mgt
import Metal
import QuartzCore

/// Configures a CAMetalLayer so that the bytes the core produced are the
/// bytes the panel is driven with.
enum MetalLayerSetup {
    static func configure(_ layer: CAMetalLayer, device: MTLDevice, pixelSize: CGSize, scale: CGFloat) {
        layer.device = device
        // Plain 8-bit unorm, not .bgra8Unorm_srgb: an sRGB format would
        // encode/decode through the sRGB curve and change the code values.
        layer.pixelFormat = QuadRenderer.pixelFormat
        layer.framebufferOnly = true
        layer.isOpaque = true
        // One drawable texel per backing pixel of the screen.
        layer.contentsScale = scale
        layer.drawableSize = pixelSize
        // If the layer were ever composited at another size, at least do not
        // blur it (at 1:1 these filters are not used at all).
        layer.magnificationFilter = .nearest
        layer.minificationFilter = .nearest
        // Present on the vertical blank; never tear.
        layer.displaySyncEnabled = true
        layer.maximumDrawableCount = 3
        layer.allowsNextDrawableTimeout = true
        layer.presentsWithTransaction = false
        // COLOUR MANAGEMENT: `colorspace = nil`.
        // CAMetalLayer.h: "The colorspace of the rendered frames. If nil, no
        // colormatching occurs. If non-nil, the rendered content will be
        // colormatched to the colorspace of the context containing this layer
        // (typically the display's colorspace)." Tagging the layer with sRGB
        // (or any other space) would make the window server convert our
        // values into the display profile — on a wide-gamut panel pure
        // (255,0,0) would arrive as something else. With nil the 8-bit values
        // are handed to the display pipeline untouched, i.e. interpreted as
        // device RGB, which is what an optical code wants. HDR/EDR is left off
        // for the same reason. (What happens after the framebuffer — the
        // display's calibration LUT, True Tone, Night Shift, the monitor's own
        // processing — is outside any application's control; see README.)
        layer.colorspace = nil
        layer.wantsExtendedDynamicRangeContent = false
    }
}

/// Borderless windows cannot become key by default; this one must, to get Esc.
private final class TransmissionNSWindow: NSWindow {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

/// Layer-hosting view whose backing layer is the CAMetalLayer. Esc or any
/// mouse click asks the controller to stop.
private final class MetalHostView: NSView {
    let metalLayer = CAMetalLayer()
    var onStopRequest: (() -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not used")
    }

    override func makeBackingLayer() -> CALayer { metalLayer }
    override var acceptsFirstResponder: Bool { true }
    override var isOpaque: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { // Esc
            onStopRequest?()
        }
        // Swallow every other key so nothing beeps or leaks to the menu.
    }

    override func cancelOperation(_ sender: Any?) { onStopRequest?() }
    override func mouseDown(with event: NSEvent) { onStopRequest?() }
    override func rightMouseDown(with event: NSEvent) { onStopRequest?() }
    override func otherMouseDown(with event: NSEvent) { onStopRequest?() }
}

/// Owns the full-screen transmission window, the display link and the engine
/// for one run. Main-thread only (the engine does its own threading).
final class TransmissionController {
    enum StopReason {
        case user            // Esc, click or the Stop button
        case limitReached    // the stop-after amount was sent
        case displayChanged  // the screen configuration changed under us
        case renderFailed    // the core refused to render a frame
    }

    struct StartFailure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    let session: TxSession
    let display: DisplayInfo
    let hold: Int
    /// Non-fatal observations made while starting (shown in the control window).
    private(set) var startNotes: [String] = []
    /// Called on the main thread when the run ends for any reason other than
    /// an explicit `stop()` call by the owner.
    var onStopped: ((StopReason) -> Void)?

    private let engine: TransmissionEngine
    private let window: TransmissionNSWindow
    private let hostView: MetalHostView
    private var ticker: DisplayTicker?
    private var sleepAssertion: IOPMAssertionID = 0
    private var cursorHidden = false
    private var screenObserver: NSObjectProtocol?
    private var running = false
    private(set) var finalSnapshot: TransmissionEngine.Snapshot?

    init(session: TxSession, display: DisplayInfo, dataFPS: Int, frameLimit: UInt64?, magnification: Int = 1,
         freezeFrame: UInt32? = nil, presentsEveryRefresh: Bool = false) throws {
        guard let screen = display.screen else {
            throw StartFailure(message: "The selected display is no longer connected.")
        }
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw StartFailure(message: "Metal is not available on this Mac.")
        }
        let pixelSize = screen.convertRectToBacking(screen.frame).size
        guard QuadRenderer.centredOrigin(regionWidth: session.width * magnification,
                                         regionHeight: session.height * magnification,
                                         targetWidth: Int(pixelSize.width.rounded()),
                                         targetHeight: Int(pixelSize.height.rounded())) != nil else {
            throw StartFailure(message: "The prepared \(session.width) × \(session.height) region no longer fits "
                + "the display (\(Int(pixelSize.width)) × \(Int(pixelSize.height)) px). Prepare again.")
        }

        self.session = session
        self.display = display
        hold = display.hold(forDataFPS: dataFPS)

        let renderer = try QuadRenderer(device: device)
        renderer.magnification = magnification
        hostView = MetalHostView(frame: NSRect(origin: .zero, size: screen.frame.size))
        MetalLayerSetup.configure(hostView.metalLayer, device: device, pixelSize: pixelSize,
                                  scale: screen.backingScaleFactor)
        engine = try TransmissionEngine(session: session, renderer: renderer, layer: hostView.metalLayer,
                                        hold: hold, frameLimit: frameLimit)
        engine.freezeFrame = freezeFrame
        engine.presentsEveryRefresh = presentsEveryRefresh

        window = TransmissionNSWindow(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered,
                                      defer: false)
        window.isReleasedWhenClosed = false
        window.backgroundColor = .black
        window.isOpaque = true
        window.hasShadow = false
        window.animationBehavior = .none
        window.hidesOnDeactivate = false
        window.isMovable = false
        window.acceptsMouseMovedEvents = false
        // Above the menu bar, the Dock and everything else the window server
        // draws on this screen.
        window.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        window.contentView = hostView
        window.setFrame(screen.frame, display: false)
    }

    /// Puts the window on the chosen screen and starts the stream.
    func start() throws {
        guard !running, let screen = display.screen else {
            throw StartFailure(message: "The selected display is no longer connected.")
        }
        engine.onFinished = { [weak self] in
            guard let self, self.running else { return }
            let failed = self.engine.snapshot().renderFailed
            self.finish(reason: failed ? .renderFailed : .limitReached)
        }
        hostView.onStopRequest = { [weak self] in self?.finish(reason: .user) }

        // Have the first frames uploaded before the window appears so the
        // stream starts on the first refresh rather than after a few black ones.
        engine.prime()
        _ = engine.waitUntilPrimed(timeout: 3)

        window.setFrame(screen.frame, display: true)
        window.orderFrontRegardless()
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(hostView)
        NSApp.activate(ignoringOtherApps: true)

        // Check that what AppKit gave us really is 1 texel : 1 backing pixel.
        let layer = hostView.metalLayer
        let backing = hostView.convertToBacking(hostView.bounds).size
        if abs(backing.width - layer.drawableSize.width) > 0.5 || abs(backing.height - layer.drawableSize.height) > 0.5 {
            startNotes.append("The window's backing size (\(Int(backing.width)) × \(Int(backing.height)) px) differs "
                + "from the drawable (\(Int(layer.drawableSize.width)) × \(Int(layer.drawableSize.height)) px); "
                + "output is being scaled.")
        }
        if window.screen != screen {
            startNotes.append("macOS placed the transmission window on a different screen than the one selected.")
        }

        NSCursor.hide()
        cursorHidden = true
        var assertion: IOPMAssertionID = 0
        if IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleDisplaySleep as CFString,
                                       IOPMAssertionLevel(kIOPMAssertionLevelOn),
                                       "PhotonBridge is transmitting" as CFString, &assertion) == kIOReturnSuccess {
            sleepAssertion = assertion
        } else {
            startNotes.append("Could not prevent display sleep; keep the Mac awake manually.")
        }

        screenObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
        ) { [weak self] _ in
            self?.finish(reason: .displayChanged)
        }

        let engine = self.engine
        let ticker = DisplayTicker(screen: screen, refreshHz: display.refreshHz) { tick in
            engine.tick(tick)
        }
        self.ticker = ticker
        running = true
        if !ticker.start() {
            teardown()
            throw StartFailure(message: "A display link for “\(display.name)” could not be started.")
        }
    }

    /// Stops the stream and closes the window. Does not call `onStopped`.
    func stop() {
        teardown()
    }

    func snapshot() -> TransmissionEngine.Snapshot {
        finalSnapshot ?? engine.snapshot()
    }

    /// Describes the window and layer as configured, without showing
    /// anything (`--windowtest`). Each entry is (description, passed).
    func configurationReport() -> [(String, Bool)] {
        let layer = hostView.metalLayer
        let expected = display.screen.map { $0.convertRectToBacking($0.frame).size } ?? .zero
        let backing = hostView.convertToBacking(hostView.bounds).size
        return [
            ("view is backed by the CAMetalLayer", hostView.layer === layer),
            ("window frame \(window.frame) equals the screen frame", window.frame == display.screen?.frame),
            ("window level \(window.level.rawValue) is the shielding level (above menu bar \(NSWindow.Level.mainMenu.rawValue))",
             window.level.rawValue == Int(CGShieldingWindowLevel()) && window.level.rawValue > NSWindow.Level.mainMenu.rawValue),
            ("drawable \(Int(layer.drawableSize.width))x\(Int(layer.drawableSize.height)) equals the screen's backing pixels",
             layer.drawableSize == expected),
            ("view backing size \(Int(backing.width))x\(Int(backing.height)) equals the drawable (1 texel per pixel)",
             backing == layer.drawableSize),
            ("layer contentsScale \(layer.contentsScale) equals the screen scale", layer.contentsScale == CGFloat(display.scale)),
            ("pixel format is bgra8Unorm (not sRGB)", layer.pixelFormat == .bgra8Unorm),
            ("layer colorspace is nil (no colour matching)", layer.colorspace == nil),
            ("displaySyncEnabled", layer.displaySyncEnabled),
            ("window is opaque black, borderless", window.isOpaque && window.styleMask == [.borderless]),
        ]
    }

    /// What is really on screen while running (`--transmit-test`).
    func onScreenReport() -> [String] {
        let layer = hostView.metalLayer
        let backing = hostView.convertToBacking(hostView.bounds).size
        var lines: [String] = []
        lines.append("window #\(window.windowNumber) frame \(window.frame) level \(window.level.rawValue) visible \(window.isVisible)"
            + " key \(window.isKeyWindow) occlusionVisible \(window.occlusionState.contains(.visible))"
            + " backingScale \(window.backingScaleFactor)")
        lines.append("window.screen frame \(String(describing: window.screen?.frame)) sameAsSelected \(window.screen == display.screen)")
        lines.append("window.colorSpace \(window.colorSpace?.localizedName ?? "nil")  screen.colorSpace \(window.screen?.colorSpace?.localizedName ?? "nil")")
        lines.append("view bounds \(hostView.bounds) backing \(Int(backing.width))x\(Int(backing.height))"
            + "  layer bounds \(layer.bounds) contentsScale \(layer.contentsScale) drawable \(Int(layer.drawableSize.width))x\(Int(layer.drawableSize.height))")
        lines.append("layer pixelFormat \(layer.pixelFormat.rawValue) colorspace \(layer.colorspace.map { String(describing: $0.name) } ?? "nil")"
            + " wantsEDR \(layer.wantsExtendedDynamicRangeContent) opaque \(layer.isOpaque) displaySync \(layer.displaySyncEnabled)"
            + " contentsGravity \(layer.contentsGravity.rawValue)")
        if let screen = window.screen {
            let insets = screen.safeAreaInsets
            lines.append("screen safeAreaInsets top \(insets.top) left \(insets.left) bottom \(insets.bottom) right \(insets.right)"
                + "  auxiliaryTopLeftArea \(String(describing: screen.auxiliaryTopLeftArea))"
                + "  auxiliaryTopRightArea \(String(describing: screen.auxiliaryTopRightArea))")
            lines.append("screen visibleFrame \(screen.visibleFrame)  maxFPS \(screen.maximumFramesPerSecond)"
                + "  minRefreshInterval \(screen.minimumRefreshInterval) maxRefreshInterval \(screen.maximumRefreshInterval)"
                + "  displayUpdateGranularity \(screen.displayUpdateGranularity)")
            lines.append("screen EDR: current max \(screen.maximumExtendedDynamicRangeColorComponentValue)"
                + "  potential \(screen.maximumPotentialExtendedDynamicRangeColorComponentValue)"
                + "  reference \(screen.maximumReferenceExtendedDynamicRangeColorComponentValue)")
        }
        lines.append("app active \(NSApp.isActive)  cursor hidden by app \(cursorHidden)  startNotes \(startNotes)")
        return lines
    }

    private func finish(reason: StopReason) {
        guard running else { return }
        teardown()
        onStopped?(reason)
    }

    private func teardown() {
        guard running else { return }
        running = false
        ticker?.stop()
        ticker = nil
        finalSnapshot = engine.snapshot()
        engine.stop()
        if let screenObserver {
            NotificationCenter.default.removeObserver(screenObserver)
            self.screenObserver = nil
        }
        if sleepAssertion != 0 {
            IOPMAssertionRelease(sleepAssertion)
            sleepAssertion = 0
        }
        if cursorHidden {
            NSCursor.unhide()
            cursorHidden = false
        }
        window.orderOut(nil)
        window.close()
    }

    deinit {
        // Balanced cleanup if the owner drops us while running.
        if sleepAssertion != 0 { IOPMAssertionRelease(sleepAssertion) }
        if cursorHidden { NSCursor.unhide() }
    }
}
