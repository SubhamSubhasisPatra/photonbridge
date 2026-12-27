import AppKit
import Combine
import PhotonCore

/// One file or folder the user picked.
struct SourceItem: Identifiable, Hashable {
    let url: URL
    let isDirectory: Bool
    var id: String { url.path }
    var name: String { url.lastPathComponent }
    var location: String { (url.deletingLastPathComponent().path as NSString).abbreviatingWithTildeInPath }
}

enum SourceMode: String, CaseIterable, Identifiable {
    case files = "Files & Folders"
    case testPattern = "Test Pattern"
    var id: String { rawValue }
}

/// A session the core has packed and is ready to render, plus the settings it
/// was built for (changing any of them needs a new session).
struct PreparedSession {
    let session: TxSession
    /// Pixel size of the display the active region was sized for.
    let displayPixelWidth: Int
    let displayPixelHeight: Int
    let profile: String
    let mode: SourceMode
    /// Physical pixels per frame pixel (integer replication).
    let magnification: Int
    var info: PbTxInfo { session.info }

    func fits(_ display: DisplayInfo, magnification: Int) -> Bool {
        display.pixelWidth == displayPixelWidth && display.pixelHeight == displayPixelHeight
            && magnification == self.magnification
    }
}

struct Warning: Identifiable, Hashable {
    enum Severity { case caution, blocking }
    let severity: Severity
    let text: String
    var id: String { text }
}

/// State and actions behind the control window. Main-thread only.
final class AppModel: ObservableObject {
    static let parityChoices: [Int32] = [-1, 16, 32, 48, 64]
    static let fpsChoices: [Int] = [60, 30, 20, 15, 10, 5]
    static let stopAfterChoices: [Double] = [0, 1.5, 2, 3, 5] // 0 = until stopped

    // Source
    @Published var mode: SourceMode = .files { didSet { if mode != oldValue { invalidate() } } }
    @Published private(set) var items: [SourceItem] = []
    @Published private(set) var itemSummaries: [String: Photon.ScanSummary] = [:]
    @Published private(set) var scan: Photon.ScanSummary?
    @Published private(set) var isScanning = false
    @Published var isDropTargeted = false

    // Settings
    let profiles = Photon.profiles
    @Published var profileName: String { didSet { if profileName != oldValue { invalidate() } } }
    @Published var rsParity: Int32 = -1 { didSet { if rsParity != oldValue { invalidate() } } }
    /// 10 by default: slow panels (some need 40 ms to change a pixel) blend
    /// consecutive frames at 30, and a first link matters more than speed.
    @Published var dataFPS = 10
    /// Physical pixels per frame pixel; 0 = automatic (the display's backing
    /// scale: 2 on a Retina panel, 1 on an ordinary monitor).
    @Published var pixelScale = 0 { didSet { if pixelScale != oldValue { revalidateForDisplay() } } }
    static let pixelScaleChoices = [0, 1, 2, 3, 4]

    func magnification(for display: DisplayInfo?) -> Int {
        pixelScale > 0 ? pixelScale : max(1, Int((display?.scale ?? 1).rounded()))
    }
    var magnification: Int { magnification(for: selectedDisplay) }
    @Published var stopAfter: Double = 0
    @Published private(set) var displays: [DisplayInfo] = []
    @Published var displayID: CGDirectDisplayID = 0 { didSet { if displayID != oldValue { revalidateForDisplay() } } }

    // Session / run
    @Published private(set) var prepared: PreparedSession?
    @Published private(set) var isPreparing = false
    @Published private(set) var errorMessage: String?
    @Published private(set) var isRunning = false
    @Published private(set) var live: TransmissionEngine.Snapshot?
    @Published private(set) var runNotes: [String] = []
    @Published private(set) var lastStop: String?

    private var scanGeneration = 0
    private var prepareGeneration = 0
    private var controller: TransmissionController?
    private var statsTimer: Timer?
    private var screenObserver: NSObjectProtocol?
    private let workQueue = DispatchQueue(label: "dev.photonbridge.prepare", qos: .userInitiated)
    private let scanQueue = DispatchQueue(label: "dev.photonbridge.scan", qos: .utility)

    init() {
        profileName = Photon.profiles.contains { $0.name == Photon.defaultProfileName }
            ? Photon.defaultProfileName
            : (Photon.profiles.first?.name ?? Photon.defaultProfileName)
        refreshDisplays(selectPreferred: true)
        screenObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
        ) { [weak self] _ in
            self?.refreshDisplays(selectPreferred: false)
        }
    }

    deinit {
        if let screenObserver { NotificationCenter.default.removeObserver(screenObserver) }
    }

    // MARK: Derived values

    var selectedProfile: Photon.Profile? { profiles.first { $0.name == profileName } }
    var selectedDisplay: DisplayInfo? { displays.first { $0.id == displayID } }
    var settingsLocked: Bool { isPreparing || isRunning }

    var hold: Int { selectedDisplay?.hold(forDataFPS: dataFPS) ?? 1 }
    /// Data frames per second that really result on the selected display.
    var effectiveFPS: Double { selectedDisplay?.effectiveFPS(forDataFPS: dataFPS) ?? Double(dataFPS) }

    var canPrepare: Bool {
        guard !settingsLocked, let display = selectedDisplay, display.fitsMinimumRegion else { return false }
        return mode == .testPattern || !items.isEmpty
    }

    var canStart: Bool { prepared != nil && !settingsLocked }

    /// Stop-after only makes sense when there is source data to count against.
    var stopAfterApplies: Bool { mode == .files }

    /// Data frames after which `stopAfter` × the source data has been shown.
    var frameLimit: UInt64? {
        guard stopAfter > 0, let info = prepared?.info, info.source_symbols > 0, info.tiles > 0 else { return nil }
        return UInt64((stopAfter * Double(info.source_symbols) / Double(info.tiles)).rounded(.up))
    }

    var selectionSummary: String {
        if items.isEmpty { return "Nothing selected" }
        if isScanning && scan == nil { return "Counting…" }
        guard let scan else { return "Could not read the selection" }
        var parts = [Fmt.count(scan.files, "file", "files")]
        if scan.dirs > 0 { parts.append(Fmt.count(scan.dirs, "folder", "folders")) }
        parts.append(Fmt.bytes(scan.bytes))
        return parts.joined(separator: " · ") + (isScanning ? " (updating…)" : "")
    }

    var warnings: [Warning] {
        guard let display = selectedDisplay else {
            return [Warning(severity: .blocking, text: "No display is available.")]
        }
        var result: [Warning] = []
        if display.pixelWidth / magnification(for: display) < 640 || display.pixelHeight / magnification(for: display) < 360 {
            result.append(Warning(severity: .blocking, text:
                "At \(magnification(for: display))× pixel scale “\(display.name)” is too small for the smallest 640 × 360 frame. "
                + "Choose a smaller pixel scale."))
        } else if !display.fitsMinimumRegion {
            result.append(Warning(severity: .blocking, text:
                "“\(display.name)” is \(display.pixelWidth) × \(display.pixelHeight) px, which cannot fit the "
                + "smallest 640 × 360 active region."))
        }
        if !display.is60Hz {
            let effective = display.effectiveFPS(forDataFPS: dataFPS)
            result.append(Warning(severity: .caution, text:
                "“\(display.name)” refreshes at \(display.refreshText), not 60 Hz. Each data frame will be held for "
                + "\(display.hold(forDataFPS: dataFPS)) refresh\(display.hold(forDataFPS: dataFPS) == 1 ? "" : "es") "
                + "(\(Fmt.fps(effective)) data fps). The frame-rate choices assume a 60 Hz panel; set the display "
                + "to a fixed 60 Hz in System Settings ▸ Displays for predictable timing."))
        }
        switch display.isPixelExact {
        case .some(false):
            result.append(Warning(severity: .caution, text:
                "“\(display.name)” is in a scaled mode: macOS renders \(display.pixelWidth) × \(display.pixelHeight) px "
                + "and it is resampled to the \(display.nativeWidth ?? 0) × \(display.nativeHeight ?? 0) panel, which "
                + "blurs the code. Pixel-exact output needs a 1:1 mode (the panel’s native resolution, or exactly "
                + "half of it in HiDPI)."))
        case .none where display.scale > 1:
            result.append(Warning(severity: .caution, text:
                "“\(display.name)” is in a HiDPI mode and does not report its native resolution, so 1:1 pixel "
                + "mapping cannot be confirmed. Pixel-exact output needs a mode whose pixel size equals the panel’s."))
        default:
            break
        }
        if let prepared, prepared.info.skipped > 0 {
            result.append(Warning(severity: .caution, text:
                "\(prepared.info.skipped) selected \(prepared.info.skipped == 1 ? "entry" : "entries") could not be "
                + "read and \(prepared.info.skipped == 1 ? "is" : "are") not part of this session."))
        }
        return result
    }

    // MARK: Source list

    func add(urls: [URL]) {
        guard !settingsLocked else { return }
        var known = Set(items.map(\.id))
        var added = false
        for url in urls where url.isFileURL {
            let standardized = url.standardizedFileURL
            var isDirectory: ObjCBool = false
            guard FileManager.default.fileExists(atPath: standardized.path, isDirectory: &isDirectory),
                  known.insert(standardized.path).inserted else { continue }
            items.append(SourceItem(url: standardized, isDirectory: isDirectory.boolValue))
            added = true
        }
        if added {
            if mode != .files { mode = .files }
            selectionChanged()
        }
    }

    func remove(_ item: SourceItem) {
        guard !settingsLocked else { return }
        items.removeAll { $0.id == item.id }
        itemSummaries[item.id] = nil
        selectionChanged()
    }

    func clearItems() {
        guard !settingsLocked, !items.isEmpty else { return }
        items.removeAll()
        itemSummaries.removeAll()
        selectionChanged()
    }

    func presentOpenPanel(folders: Bool) {
        guard !settingsLocked else { return }
        let panel = NSOpenPanel()
        panel.canChooseFiles = !folders
        panel.canChooseDirectories = folders
        panel.allowsMultipleSelection = true
        panel.resolvesAliases = true
        panel.prompt = "Add"
        panel.message = folders ? "Choose folders to transmit" : "Choose files to transmit"
        if panel.runModal() == .OK {
            add(urls: panel.urls)
        }
    }

    private func selectionChanged() {
        invalidate()
        scanGeneration += 1
        let generation = scanGeneration
        let snapshot = items
        guard !snapshot.isEmpty else {
            scan = nil
            isScanning = false
            return
        }
        isScanning = true
        let missing = snapshot.filter { itemSummaries[$0.id] == nil }
        scanQueue.async { [weak self] in
            // Per-item figures for the list, then the figure for the whole
            // selection (the core's own count of what would be sent).
            for item in missing {
                let summary = Photon.scan(paths: [item.url.path])
                DispatchQueue.main.async {
                    guard let self, self.scanGeneration == generation, let summary else { return }
                    self.itemSummaries[item.id] = summary
                }
            }
            let total = Photon.scan(paths: snapshot.map(\.url.path))
            DispatchQueue.main.async {
                guard let self, self.scanGeneration == generation else { return }
                self.scan = total
                self.isScanning = false
            }
        }
    }

    // MARK: Displays

    func refreshDisplays(selectPreferred: Bool) {
        let current = DisplayInfo.all()
        displays = current
        if selectPreferred || !current.contains(where: { $0.id == displayID }) {
            displayID = DisplayInfo.preferred(in: current)?.id ?? 0
        }
        revalidateForDisplay()
    }

    /// The active region is sized for a display's pixel dimensions; a session
    /// stays usable on any display (or mode) with the same dimensions.
    private func revalidateForDisplay() {
        guard let prepared else { return }
        if let display = selectedDisplay, prepared.fits(display, magnification: magnification(for: display)) { return }
        invalidate()
    }

    // MARK: Prepare

    /// Drops the prepared session; it was built for other settings.
    private func invalidate() {
        prepareGeneration += 1
        if prepared != nil { prepared = nil }
        if errorMessage != nil { errorMessage = nil }
        if !isRunning {
            live = nil
            lastStop = nil
            runNotes = []
        }
    }

    func prepare() {
        guard canPrepare, let display = selectedDisplay else { return }
        prepareGeneration += 1
        let generation = prepareGeneration
        let (mode, profile, parity) = (self.mode, profileName, rsParity)
        let magnification = magnification(for: display)
        // The core sizes the frame for the display as seen through the pixel
        // replication: a 3024-pixel-wide Retina panel at 2x is a 1512-pixel one.
        let (frameAreaWidth, frameAreaHeight) = (display.pixelWidth / magnification, display.pixelHeight / magnification)
        let paths = items.map(\.url.path)
        prepared = nil
        errorMessage = nil
        live = nil
        lastStop = nil
        runNotes = []
        isPreparing = true
        workQueue.async { [weak self] in
            let result: Result<TxSession, Error> = Result {
                switch mode {
                case .files:
                    return try TxSession.create(paths: paths, profile: profile, displayWidth: frameAreaWidth,
                                                displayHeight: frameAreaHeight, rsParity: parity)
                case .testPattern:
                    return try TxSession.createTestPattern(profile: profile, displayWidth: frameAreaWidth,
                                                           displayHeight: frameAreaHeight, rsParity: parity)
                }
            }
            DispatchQueue.main.async {
                guard let self else { return }
                self.isPreparing = false
                guard generation == self.prepareGeneration else { return }
                switch result {
                case .success(let session):
                    self.prepared = PreparedSession(session: session, displayPixelWidth: display.pixelWidth,
                                                    displayPixelHeight: display.pixelHeight, profile: profile,
                                                    mode: mode, magnification: magnification)
                    // The display may have changed while the core was packing.
                    self.revalidateForDisplay()
                    if self.prepared == nil {
                        self.errorMessage = "The display changed while preparing. Prepare again."
                    }
                case .failure(let error):
                    self.errorMessage = error.localizedDescription
                }
            }
        }
    }

    // MARK: Run

    func start() {
        guard canStart else { return }
        // Re-read the screens: the mode may have changed since preparing
        // (this drops the session if it no longer fits).
        refreshDisplays(selectPreferred: false)
        guard let prepared, let display = selectedDisplay,
              prepared.fits(display, magnification: magnification(for: display)) else {
            errorMessage = "The display changed since the session was prepared. Prepare again."
            return
        }
        errorMessage = nil
        lastStop = nil
        live = nil
        do {
            let controller = try TransmissionController(session: prepared.session, display: display,
                                                        dataFPS: dataFPS, frameLimit: frameLimit,
                                                        magnification: prepared.magnification)
            controller.onStopped = { [weak self] reason in self?.transmissionEnded(reason) }
            try controller.start()
            self.controller = controller
            runNotes = controller.startNotes
            isRunning = true
            let timer = Timer(timeInterval: 0.2, repeats: true) { [weak self] _ in
                guard let self, let controller = self.controller else { return }
                self.live = controller.snapshot()
            }
            RunLoop.main.add(timer, forMode: .common)
            statsTimer = timer
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func stop() {
        guard let controller else { return }
        controller.stop()
        transmissionEnded(.user)
    }

    private func transmissionEnded(_ reason: TransmissionController.StopReason) {
        statsTimer?.invalidate()
        statsTimer = nil
        if let controller {
            live = controller.snapshot()
        }
        controller = nil
        isRunning = false
        switch reason {
        case .user:
            lastStop = "Stopped."
        case .limitReached:
            lastStop = "Stopped after \(Fmt.multiple(stopAfter)) the source data."
        case .displayChanged:
            lastStop = "Stopped: the display configuration changed."
            refreshDisplays(selectPreferred: false)
        case .renderFailed:
            lastStop = "Stopped: the core could not render a frame."
        }
        NSApp.activate(ignoringOtherApps: true)
        NSApp.windows.first { $0.identifier?.rawValue == "control" }?.makeKeyAndOrderFront(nil)
    }

    func shutdown() {
        if isRunning { stop() }
    }

    // MARK: Read-outs

    /// "pass 1: 62 %" while source symbols are still being shown for the
    /// first time, then the multiple of the source data sent so far.
    func streamSentText(frames: UInt64) -> String {
        guard let info = prepared?.info else { return "—" }
        guard info.source_symbols > 0 else {
            return "test pattern — \(Fmt.grouped(frames)) frames, no file data"
        }
        let ratio = Double(frames) * Double(info.tiles) / Double(info.source_symbols)
        if ratio < 1 {
            return String(format: "pass 1: %.0f %%", (ratio * 100).rounded(.down))
        }
        return String(format: "%.1f× the source data (repair symbols)", (ratio * 10).rounded(.down) / 10)
    }
}
