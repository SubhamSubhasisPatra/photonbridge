import AppKit
import SwiftUI

/// Window content view that accepts dropped files and folders anywhere in the
/// control window and hands them to the model.
final class DropContainerView: NSView {
    var onDrop: (([URL]) -> Void)?
    var onTargetedChange: ((Bool) -> Void)?
    var isEnabled: () -> Bool = { true }

    private static let readOptions: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]

    override init(frame: NSRect) {
        super.init(frame: frame)
        registerForDraggedTypes([.fileURL])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not used")
    }

    private func accepts(_ sender: NSDraggingInfo) -> Bool {
        isEnabled() && sender.draggingPasteboard.canReadObject(forClasses: [NSURL.self], options: Self.readOptions)
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        guard accepts(sender) else { return [] }
        onTargetedChange?(true)
        return .copy
    }

    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
        accepts(sender) ? .copy : []
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        onTargetedChange?(false)
    }

    override func draggingEnded(_ sender: NSDraggingInfo) {
        onTargetedChange?(false)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        onTargetedChange?(false)
        guard accepts(sender),
              let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: Self.readOptions) as? [URL],
              !urls.isEmpty else { return false }
        onDrop?(urls)
        return true
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private let model = AppModel()
    private var window: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = makeMainMenu()

        let container = DropContainerView(frame: NSRect(x: 0, y: 0, width: 640, height: 780))
        container.onDrop = { [model] urls in model.add(urls: urls) }
        container.onTargetedChange = { [model] targeted in
            if model.isDropTargeted != targeted { model.isDropTargeted = targeted }
        }
        container.isEnabled = { [model] in !model.settingsLocked }

        let hosting = NSHostingView(rootView: ControlView(model: model))
        hosting.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: container.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])

        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 780),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable],
                              backing: .buffered, defer: false)
        window.identifier = NSUserInterfaceItemIdentifier("control")
        window.title = "PhotonBridge Transmitter"
        window.subtitle = Photon.version
        window.isReleasedWhenClosed = false
        window.contentMinSize = NSSize(width: 560, height: 520)
        window.contentView = container
        window.delegate = self
        window.center()
        window.setFrameAutosaveName("PhotonBridgeControlWindow")
        window.makeKeyAndOrderFront(nil)
        self.window = window
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationWillTerminate(_ notification: Notification) {
        model.shutdown()
    }

    func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }

    /// Files dropped on the Dock icon or opened with "Open With".
    func application(_ application: NSApplication, open urls: [URL]) {
        model.add(urls: urls)
    }

    func windowWillClose(_ notification: Notification) {
        model.shutdown()
    }

    // MARK: Menu

    @objc private func addFiles(_ sender: Any?) { model.presentOpenPanel(folders: false) }
    @objc private func addFolder(_ sender: Any?) { model.presentOpenPanel(folders: true) }
    @objc private func clearSelection(_ sender: Any?) { model.clearItems() }

    private func makeMainMenu() -> NSMenu {
        let appName = "PhotonBridge Transmitter"
        let main = NSMenu()

        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "About \(appName)", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide \(appName)", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        let hideOthers = appMenu.addItem(withTitle: "Hide Others", action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(withTitle: "Show All", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit \(appName)", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        main.addItem(submenu(appMenu, title: appName))

        let fileMenu = NSMenu(title: "File")
        fileMenu.addItem(menuItem("Add Files…", #selector(addFiles(_:)), "o"))
        let addFolderItem = menuItem("Add Folder…", #selector(addFolder(_:)), "o")
        addFolderItem.keyEquivalentModifierMask = [.command, .shift]
        fileMenu.addItem(addFolderItem)
        fileMenu.addItem(menuItem("Clear Selection", #selector(clearSelection(_:)), ""))
        fileMenu.addItem(.separator())
        fileMenu.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        main.addItem(submenu(fileMenu, title: "File"))

        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        main.addItem(submenu(editMenu, title: "Edit"))

        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        windowMenu.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        main.addItem(submenu(windowMenu, title: "Window"))
        NSApp.windowsMenu = windowMenu

        return main
    }

    private func menuItem(_ title: String, _ action: Selector, _ key: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = self
        return item
    }

    private func submenu(_ menu: NSMenu, title: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.submenu = menu
        return item
    }
}
