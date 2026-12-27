import AppKit
import CoreVideo
import QuartzCore

/// One callback per refresh of a specific screen, delivered on a dedicated
/// high-priority thread (never the main thread, so UI work in the control
/// window cannot delay a frame).
///
/// macOS 14+: `NSScreen.displayLink(target:selector:)` (CADisplayLink) running
/// on its own run-loop thread. macOS 13: CVDisplayLink, which calls back on a
/// CoreVideo thread.
final class DisplayTicker {
    struct Tick {
        /// When the refresh that triggered this callback happened (host seconds).
        let timestamp: CFTimeInterval
        /// When the frame rendered now is expected to reach the display.
        let targetTimestamp: CFTimeInterval
        /// Nominal refresh period.
        let duration: CFTimeInterval
    }

    enum Backend: String {
        case caDisplayLink = "CADisplayLink"
        case cvDisplayLink = "CVDisplayLink"
    }

    let backend: Backend
    private let handler: (Tick) -> Void
    private let screen: NSScreen
    private let refreshHz: Double

    // CADisplayLink backend
    // (`AnyObject` because CADisplayLink itself is macOS 14+ and stored
    // properties cannot carry an availability annotation.)
    private var caLink: AnyObject?
    private var proxy: AnyObject?
    private var thread: Thread?
    private var runLoop: CFRunLoop?
    private let threadExited = DispatchSemaphore(value: 0)

    // CVDisplayLink backend
    private var cvLink: CVDisplayLink?

    private var running = false

    /// `forceLegacy` selects CVDisplayLink even where CADisplayLink exists
    /// (used by `--ticktest --legacy` to exercise the macOS 13 path).
    init(screen: NSScreen, refreshHz: Double, forceLegacy: Bool = false, handler: @escaping (Tick) -> Void) {
        self.screen = screen
        self.refreshHz = refreshHz
        self.handler = handler
        if #available(macOS 14.0, *), !forceLegacy {
            backend = .caDisplayLink
        } else {
            backend = .cvDisplayLink
        }
    }

    deinit {
        stop()
    }

    /// Starts ticking. Call on the main thread. Returns false if the display
    /// link could not be created (e.g. the screen went away).
    @discardableResult
    func start() -> Bool {
        guard !running else { return true }
        if #available(macOS 14.0, *), backend == .caDisplayLink {
            startCADisplayLink()
            running = true
        } else {
            running = startCVDisplayLink()
        }
        return running
    }

    /// Stops ticking. When this returns no further callbacks will be made
    /// (unless it is called from inside a callback).
    func stop() {
        guard running else { return }
        running = false
        if let cvLink {
            CVDisplayLinkStop(cvLink) // blocks until an in-flight callback returns
            self.cvLink = nil
        }
        if let runLoop, let thread {
            let link = caLink
            caLink = nil
            let onTickerThread = Thread.current == thread
            CFRunLoopPerformBlock(runLoop, CFRunLoopMode.defaultMode.rawValue) {
                if #available(macOS 14.0, *) {
                    (link as? CADisplayLink)?.invalidate()
                }
                CFRunLoopStop(CFRunLoopGetCurrent())
            }
            CFRunLoopWakeUp(runLoop)
            if !onTickerThread {
                threadExited.wait()
            }
            self.runLoop = nil
            self.thread = nil
            self.proxy = nil
        }
    }

    // MARK: CADisplayLink (macOS 14+)

    @available(macOS 14.0, *)
    private final class Proxy: NSObject {
        let handler: (Tick) -> Void
        init(handler: @escaping (Tick) -> Void) { self.handler = handler }

        @objc func fire(_ link: CADisplayLink) {
            handler(Tick(timestamp: link.timestamp, targetTimestamp: link.targetTimestamp, duration: link.duration))
        }
    }

    @available(macOS 14.0, *)
    private func startCADisplayLink() {
        let proxy = Proxy(handler: handler)
        let link = screen.displayLink(target: proxy, selector: #selector(Proxy.fire(_:)))
        // Ask for every refresh of the panel. On a variable-refresh (ProMotion)
        // display this pins the link to the maximum rate instead of letting
        // the system pick a lower one.
        let rate = Float(refreshHz.rounded())
        if rate > 0 {
            link.preferredFrameRateRange = CAFrameRateRange(minimum: rate, maximum: rate, preferred: rate)
        }
        self.proxy = proxy
        self.caLink = link

        let started = DispatchSemaphore(value: 0)
        let exited = threadExited
        var loop: CFRunLoop?
        let thread = Thread {
            loop = CFRunLoopGetCurrent()
            link.add(to: .current, forMode: .default)
            started.signal()
            CFRunLoopRun()
            exited.signal()
        }
        thread.name = "dev.photonbridge.display-link"
        thread.qualityOfService = .userInteractive
        thread.start()
        started.wait()
        self.thread = thread
        self.runLoop = loop
    }

    // MARK: CVDisplayLink (macOS 13)

    private func startCVDisplayLink() -> Bool {
        guard let displayID = DisplayInfo.displayID(of: screen) else { return false }
        var created: CVDisplayLink?
        guard CVDisplayLinkCreateWithCGDisplay(displayID, &created) == kCVReturnSuccess, let link = created else {
            return false
        }
        var timebase = mach_timebase_info_data_t()
        mach_timebase_info(&timebase)
        let secondsPerHostTick = Double(timebase.numer) / Double(timebase.denom) / 1e9
        let fallbackPeriod = refreshHz > 0 ? 1.0 / refreshHz : 1.0 / 60.0
        let handler = self.handler
        let status = CVDisplayLinkSetOutputHandler(link) { _, now, output, _, _ in
            let period = output.pointee.videoTimeScale > 0 && output.pointee.videoRefreshPeriod > 0
                ? Double(output.pointee.videoRefreshPeriod) / Double(output.pointee.videoTimeScale)
                : fallbackPeriod
            handler(Tick(timestamp: Double(now.pointee.hostTime) * secondsPerHostTick,
                         targetTimestamp: Double(output.pointee.hostTime) * secondsPerHostTick,
                         duration: period))
            return kCVReturnSuccess
        }
        guard status == kCVReturnSuccess, CVDisplayLinkStart(link) == kCVReturnSuccess else { return false }
        cvLink = link
        return true
    }
}
