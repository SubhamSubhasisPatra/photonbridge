import AppKit

// Command-line modes (--selftest, --list-displays, …) run without creating
// the application or any window.
if let exitCode = CommandLineTools.run(CommandLine.arguments) {
    exit(exitCode)
}

let application = NSApplication.shared
let appDelegate = AppDelegate()
application.delegate = appDelegate
application.setActivationPolicy(.regular)
application.run()
