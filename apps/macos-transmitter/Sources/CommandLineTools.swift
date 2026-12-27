import AppKit
import Metal
import PhotonCore
import QuartzCore
import SwiftUI

/// Headless checks runnable from a shell or CI:
///
///   --selftest <path> [--profile NAME] [--display WxH] [--bench FRAMES]
///       Links against the core, prepares a session for <path>, renders three
///       frames, checks determinism, and verifies the Metal 1:1 path byte for
///       byte in an offscreen texture. Opens no window. Exit 0 on success.
///   --list-displays
///       Prints what the app knows about the attached screens.
///   --ticktest [--seconds N] [--legacy]
///       Runs only the display link of the main screen and reports its cadence.
///   --enginetest <path> [--seconds N] [--fps F] [--display WxH] [--profile NAME] [--legacy]
///       Runs the real pacing/render/upload pipeline against a CAMetalLayer
///       that is not attached to any window (nothing appears on screen).
///   --windowtest
///       Builds the transmission window and Metal layer for every screen and
///       checks their configuration, without ever ordering the window in.
///   --transmit-test [PROFILE] [--seconds N] [--fps F] [--scale M] [--freeze [--frame N]] [--dump-frame FILE] [--display-id ID] [--every-refresh]
///       The only mode that puts something on screen: shows the test pattern
///       through the production window / engine for N seconds (at most 5),
///       then stops and prints what the window, layer and display link really
///       did. --scale is the pixel replication (0 = automatic, as in the app).
///       --freeze shows one frame for the whole run (so a screenshot can be
///       compared with --dump-frame, the raw BGRA bytes of that frame).
///       --every-refresh presents a drawable on every refresh (the engine's
///       original behaviour) instead of once per data frame, for comparison.
///       Esc or a click stops early.
///   --snapshot-ui <out.png> [--source PATH] [--dark]
///       Renders the control window's view into a PNG without showing it
///       (for documentation and layout review). With --source the selection
///       is filled in and a session is prepared first.
enum CommandLineTools {
    /// Returns an exit code if `arguments` asked for a command-line mode, or
    /// nil to launch the app normally.
    static func run(_ arguments: [String]) -> Int32? {
        let args = Array(arguments.dropFirst())
        guard let command = args.first(where: { commands.contains($0) }) else { return nil }
        let options = Options(args)
        switch command {
        case "--version":
            print("PhotonBridge Transmitter, core \(Photon.version)")
            return 0
        case "--help":
            print(usage)
            return 0
        case "--list-displays":
            return listDisplays()
        case "--selftest":
            guard let path = options.value(after: "--selftest") else { return fail("--selftest needs a path") }
            return selfTest(path: path, options: options)
        case "--ticktest":
            return tickTest(options: options)
        case "--windowtest":
            return windowTest(options: options)
        case "--snapshot-ui":
            guard let output = options.value(after: "--snapshot-ui") else { return fail("--snapshot-ui needs a PNG path") }
            return snapshotUI(output: output, options: options)
        case "--enginetest":
            guard let path = options.value(after: "--enginetest") else { return fail("--enginetest needs a path") }
            return engineTest(path: path, options: options)
        case "--transmit-test":
            return transmitTest(profile: options.value(after: "--transmit-test") ?? Photon.defaultProfileName,
                                options: options)
        default:
            return nil
        }
    }

    private static let commands: Set<String> = ["--selftest", "--list-displays", "--ticktest", "--enginetest", "--windowtest", "--snapshot-ui", "--transmit-test", "--help", "--version"]

    private static let usage = """
    PhotonBridge Transmitter
      (no arguments)                                   launch the app
      --selftest <path> [--profile NAME] [--display WxH] [--bench FRAMES]
      --list-displays
      --ticktest [--seconds N] [--legacy]
      --enginetest <path> [--seconds N] [--fps F] [--display WxH] [--profile NAME] [--legacy]
      --windowtest
      --snapshot-ui <out.png> [--source PATH] [--dark]
      --transmit-test [PROFILE] [--seconds N<=5] [--fps F] [--scale 0|1|2|3|4] [--freeze [--frame N]]
                      [--dump-frame FILE] [--display-id ID] [--every-refresh]   (SHOWS the full-screen window)
      --version | --help
    """

    private struct Options {
        let args: [String]
        init(_ args: [String]) { self.args = args }

        func value(after flag: String) -> String? {
            guard let index = args.firstIndex(of: flag), index + 1 < args.count,
                  !args[index + 1].hasPrefix("--") else { return nil }
            return args[index + 1]
        }

        func has(_ flag: String) -> Bool { args.contains(flag) }

        func double(_ flag: String, default fallback: Double) -> Double {
            value(after: flag).flatMap(Double.init) ?? fallback
        }

        var displaySize: (Int, Int)? {
            guard let text = value(after: "--display") else { return nil }
            let parts = text.lowercased().split(separator: "x").compactMap { Int($0) }
            return parts.count == 2 ? (parts[0], parts[1]) : nil
        }
    }

    private static func fail(_ message: String) -> Int32 {
        FileHandle.standardError.write(Data("error: \(message)\n".utf8))
        return 1
    }

    // MARK: --list-displays

    private static func listDisplays() -> Int32 {
        let displays = DisplayInfo.all()
        if displays.isEmpty {
            print("no displays")
            return 0
        }
        let preferred = DisplayInfo.preferred(in: displays)
        for display in displays {
            let native = display.nativeWidth.map { "\($0)x\(display.nativeHeight ?? 0)" } ?? "unknown"
            let exact = display.isPixelExact.map { $0 ? "yes" : "NO (scaled)" } ?? "unknown"
            print("\(display.id)\t\(display.name)\(display.isBuiltin ? " [built-in]" : "")\(display == preferred ? " [default]" : "")")
            print("\tpixels \(display.pixelWidth)x\(display.pixelHeight)  points \(display.pointWidth)x\(display.pointHeight)"
                + "  scale \(display.scale)  refresh \(display.refreshText)")
            print("\tpanel native \(native)  pixel-exact \(exact)  60 Hz \(display.is60Hz ? "yes" : "NO")"
                + "  fits 640x360 \(display.fitsMinimumRegion ? "yes" : "NO")")
            print("\thold at " + AppModel.fpsChoices.map { "\($0)" }.joined(separator: "/") + " fps: " + AppModel.fpsChoices.map { "\(display.hold(forDataFPS: $0))" }.joined(separator: "/"))
        }
        return 0
    }

    // MARK: --selftest

    private static func selfTest(path: String, options: Options) -> Int32 {
        var failures = 0
        func check(_ condition: Bool, _ what: String) {
            print("  [\(condition ? "ok" : "FAIL")] \(what)")
            if !condition { failures += 1 }
        }

        print("PhotonBridge Transmitter self test")
        print("core version: \(Photon.version)")
        print("profiles (\(Photon.profiles.count)):")
        for profile in Photon.profiles {
            print("  \(profile.name)\(profile.name == Photon.defaultProfileName ? " [default]" : ""): \(profile.summary)")
        }
        check(!Photon.profiles.isEmpty, "pb_profile_count/name/summary enumerate profiles")

        let profile = options.value(after: "--profile") ?? Photon.defaultProfileName
        let (displayW, displayH) = options.displaySize ?? (1920, 1080)

        let scan = Photon.scan(paths: [path])
        check(scan != nil, "pb_scan(\(path))")
        if let scan {
            print("  scan: \(scan.files) files, \(scan.dirs) dirs, \(scan.bytes) bytes")
        }

        print("pb_tx_create(profile \(profile), display \(displayW)x\(displayH), rs_parity default, bgra)")
        let session: TxSession
        do {
            let began = CACurrentMediaTime()
            session = try TxSession.create(paths: [path], profile: profile, displayWidth: displayW,
                                           displayHeight: displayH, rsParity: -1)
            print(String(format: "  created in %.3f s", CACurrentMediaTime() - began))
        } catch {
            return fail("pb_tx_create: \(error.localizedDescription)")
        }
        let info = session.info
        print("  session_id 0x\(session.sessionIDHex)  region \(info.width)x\(info.height)  files \(info.files)  skipped \(info.skipped)")
        print("  object_len \(info.object_len)  file_bytes \(info.file_bytes)  source_symbols \(info.source_symbols)"
            + "  symbol_size \(info.symbol_size)  tiles \(info.tiles)")
        print("  frames_per_pass \(info.frames_per_pass)  payload_bytes_per_frame \(info.payload_bytes_per_frame)"
            + "  raw_bits_per_frame \(info.raw_bits_per_frame)")
        print("  cell_px \(info.cell_px)  module_px \(info.module_px)  modulation \(info.modulation)  rs_parity \(info.rs_parity)")
        print(String(format: "  pack %.3f s  fec setup %.3f s", info.pack_seconds, info.fec_setup_seconds))
        for fps in [10.0, 30.0, 60.0] {
            print("  at \(Int(fps)) fps: raw optical \(Fmt.bitrate(Double(info.raw_bits_per_frame) * fps)),"
                + " max transport \(Fmt.bitrate(Double(info.payload_bytes_per_frame) * 8 * fps)),"
                + " one pass \(Fmt.duration(Double(info.frames_per_pass) / fps))")
        }
        check(info.width > 0 && info.height > 0 && Int(info.width) <= displayW && Int(info.height) <= displayH,
              "active region fits the display")
        check(info.width % 320 == 0 && info.height % 180 == 0 && info.width / 320 == info.height / 180,
              "active region is 320k x 180k")
        check(info.tiles > 0 && info.frames_per_pass > 0 && info.source_symbols > 0, "stream geometry is non-empty")

        let stride = session.width * 4
        let length = stride * session.height
        let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: length)
        let reference = UnsafeMutablePointer<UInt8>.allocate(capacity: length)
        defer {
            buffer.deallocate()
            reference.deallocate()
        }

        print("pb_tx_render")
        var hashes: [UInt64] = []
        for frame in UInt32(0)..<3 {
            memset(buffer, 0, length)
            let began = CACurrentMediaTime()
            let status = session.render(frame: frame, into: buffer, length: length, stride: stride)
            let ms = (CACurrentMediaTime() - began) * 1000
            let hash = fnv1a(buffer, length)
            hashes.append(hash)
            print(String(format: "  frame %u: status %d, %.2f ms, fnv1a %016llx", frame, status, ms, hash))
            check(status == 0, "frame \(frame) rendered")
            if frame == 0 { memcpy(reference, buffer, length) }
        }
        check(Set(hashes).count == hashes.count, "the three frames differ")
        var alphaOpaque = true
        for index in Swift.stride(from: 3, to: length, by: 4) where reference[index] != 255 {
            alphaOpaque = false
            break
        }
        print("  frame 0 alpha channel: \(alphaOpaque ? "255 everywhere" : "not uniformly 255 (ignored on screen)")")
        _ = session.render(frame: 0, into: buffer, length: length, stride: stride)
        check(memcmp(buffer, reference, length) == 0, "frame 0 renders identically the second time")
        check(session.render(frame: 0, into: buffer, length: length - 1, stride: stride) != 0,
              "a too-small buffer is rejected")

        // Sequential render cost, which bounds the data frame rate (the core
        // serialises renders, so they cannot be spread over several threads).
        let benchFrames = max(1, Int(options.double("--bench", default: 60)))
        var times: [Double] = []
        times.reserveCapacity(benchFrames)
        for frame in 0..<benchFrames {
            let began = CACurrentMediaTime()
            _ = session.render(frame: UInt32(3 + frame), into: buffer, length: length, stride: stride)
            times.append((CACurrentMediaTime() - began) * 1000)
        }
        let slowest = times.enumerated().sorted { $0.element > $1.element }.prefix(6)
        times.sort()
        print(String(format: "  timing over %d more frames: avg %.2f ms, median %.2f ms, p95 %.2f ms, max %.2f ms",
                     benchFrames, times.reduce(0, +) / Double(times.count), times[times.count / 2],
                     times[min(times.count - 1, Int(Double(times.count) * 0.95))], times[times.count - 1]))
        print("  slowest frames: " + slowest.map { String(format: "#%d %.1f ms", $0.offset + 3, $0.element) }.joined(separator: ", "))

        print("pb_tx_create_test")
        do {
            let test = try TxSession.createTestPattern(profile: profile, displayWidth: displayW,
                                                       displayHeight: displayH, rsParity: -1)
            let testLength = test.width * 4 * test.height
            let testBuffer = UnsafeMutablePointer<UInt8>.allocate(capacity: testLength)
            defer { testBuffer.deallocate() }
            let status = test.render(frame: 0, into: testBuffer, length: testLength, stride: test.width * 4)
            print("  session_id 0x\(test.sessionIDHex)  region \(test.info.width)x\(test.info.height)"
                + "  tiles \(test.info.tiles)  source_symbols \(test.info.source_symbols)")
            check(status == 0, "test-pattern frame rendered")
        } catch {
            check(false, "pb_tx_create_test: \(error.localizedDescription)")
        }

        print("error reporting")
        do {
            _ = try TxSession.create(paths: [path], profile: "no-such-profile", displayWidth: displayW,
                                     displayHeight: displayH, rsParity: -1)
            check(false, "an unknown profile is rejected")
        } catch {
            print("  message: \(error.localizedDescription)")
            check(true, "an unknown profile is rejected with a message")
        }

        print("Metal 1:1 path (offscreen)")
        if let device = MTLCreateSystemDefaultDevice() {
            do {
                let renderer = try QuadRenderer(device: device)
                // Exact fit, and a larger target with odd margins to exercise centring.
                for (targetW, targetH) in [(session.width, session.height), (session.width + 225, session.height + 147)] {
                    let mismatch = try offscreenMismatch(renderer: renderer, session: session, pixels: reference,
                                                         targetWidth: targetW, targetHeight: targetH)
                    check(mismatch == 0, "\(targetW)x\(targetH) target: region bytes identical, border black"
                        + (mismatch == 0 ? "" : " (\(mismatch) bytes differ)"))
                }
                // Pixel replication, as used on Retina panels.
                for scale in [2, 3] {
                    renderer.magnification = scale
                    let (targetW, targetH) = (session.width * scale + 101, session.height * scale + 63)
                    let mismatch = try offscreenMismatch(renderer: renderer, session: session, pixels: reference,
                                                         targetWidth: targetW, targetHeight: targetH)
                    check(mismatch == 0, "\(scale)x pixel scale on \(targetW)x\(targetH): every frame pixel is an exact \(scale)x\(scale) block"
                        + (mismatch == 0 ? "" : " (\(mismatch) bytes differ)"))
                }
                renderer.magnification = 1
            } catch {
                check(false, "Metal: \(error.localizedDescription)")
            }
        } else {
            print("  [skipped] no Metal device in this environment")
        }

        print(failures == 0 ? "SELFTEST PASSED" : "SELFTEST FAILED (\(failures) check\(failures == 1 ? "" : "s"))")
        return failures == 0 ? 0 : 1
    }

    /// Draws `pixels` through the production renderer into an offscreen
    /// BGRA8Unorm target and returns the number of bytes that differ from the
    /// expected image (source bytes in the centred region with alpha forced
    /// to 255, opaque black elsewhere).
    private static func offscreenMismatch(renderer: QuadRenderer, session: TxSession, pixels: UnsafePointer<UInt8>,
                                          targetWidth: Int, targetHeight: Int) throws -> Int {
        let (width, height) = (session.width, session.height)
        let source = try renderer.makeFrameTexture(width: width, height: height)
        source.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0, withBytes: pixels,
                       bytesPerRow: width * 4)

        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: QuadRenderer.pixelFormat, width: targetWidth, height: targetHeight, mipmapped: false)
        descriptor.usage = [.renderTarget, .shaderRead]
        descriptor.storageMode = .shared
        guard let target = renderer.device.makeTexture(descriptor: descriptor),
              let commandBuffer = renderer.commandQueue.makeCommandBuffer(),
              let origin = QuadRenderer.centredOrigin(regionWidth: width * renderer.magnification,
                                                      regionHeight: height * renderer.magnification,
                                                      targetWidth: targetWidth, targetHeight: targetHeight) else {
            throw QuadRenderer.Failure(message: "offscreen target could not be created")
        }
        renderer.encode(into: commandBuffer, target: target, source: source)
        commandBuffer.commit()
        commandBuffer.waitUntilCompleted()

        let targetStride = targetWidth * 4
        let readback = UnsafeMutablePointer<UInt8>.allocate(capacity: targetStride * targetHeight)
        defer { readback.deallocate() }
        target.getBytes(readback, bytesPerRow: targetStride, from: MTLRegionMake2D(0, 0, targetWidth, targetHeight),
                        mipmapLevel: 0)

        var mismatches = 0
        let scale = renderer.magnification
        for y in 0..<targetHeight {
            let row = readback + y * targetStride
            let insideY = y >= origin.y && y < origin.y + height * scale
            for x in 0..<targetWidth {
                let got = row + x * 4
                if insideY, x >= origin.x, x < origin.x + width * scale {
                    let want = pixels + (((y - origin.y) / scale) * width + (x - origin.x) / scale) * 4
                    if got[0] != want[0] { mismatches += 1 }
                    if got[1] != want[1] { mismatches += 1 }
                    if got[2] != want[2] { mismatches += 1 }
                    if got[3] != 255 { mismatches += 1 }
                } else {
                    if got[0] != 0 { mismatches += 1 }
                    if got[1] != 0 { mismatches += 1 }
                    if got[2] != 0 { mismatches += 1 }
                    if got[3] != 255 { mismatches += 1 }
                }
            }
        }
        return mismatches
    }

    private static func fnv1a(_ bytes: UnsafePointer<UInt8>, _ count: Int) -> UInt64 {
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for index in 0..<count {
            hash ^= UInt64(bytes[index])
            hash = hash &* 0x0000_0100_0000_01b3
        }
        return hash
    }

    // MARK: --windowtest

    private static func windowTest(options: Options) -> Int32 {
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        var failures = 0
        for display in DisplayInfo.all() {
            print("\(display.menuTitle)")
            do {
                let session = try TxSession.createTestPattern(profile: Photon.defaultProfileName,
                                                              displayWidth: display.pixelWidth,
                                                              displayHeight: display.pixelHeight, rsParity: -1)
                // Created but never started: the window stays off screen.
                let controller = try TransmissionController(session: session, display: display, dataFPS: 30,
                                                            frameLimit: nil)
                print("  region \(session.width)x\(session.height), hold \(controller.hold)")
                for (text, passed) in controller.configurationReport() {
                    print("  [\(passed ? "ok" : "FAIL")] \(text)")
                    if !passed { failures += 1 }
                }
            } catch {
                print("  [FAIL] \(error.localizedDescription)")
                failures += 1
            }
        }
        print(failures == 0 ? "WINDOWTEST PASSED (window was not shown)" : "WINDOWTEST FAILED")
        return failures == 0 ? 0 : 1
    }

    // MARK: --snapshot-ui

    private static func snapshotUI(output: String, options: Options) -> Int32 {
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited) // no Dock icon, never frontmost
        if options.has("--dark") {
            app.appearance = NSAppearance(named: .darkAqua)
        }
        let model = AppModel()
        func pump(_ seconds: Double, until done: () -> Bool = { false }) {
            let deadline = Date().addingTimeInterval(seconds)
            while Date() < deadline, !done() {
                RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.02))
            }
        }
        if let source = options.value(after: "--source") {
            model.add(urls: [URL(fileURLWithPath: source)])
            pump(5) { !model.isScanning }
            model.prepare()
            pump(60) { !model.isPreparing }
        }
        let size = NSSize(width: 640, height: options.has("--source") ? 1040 : 780)
        let hosting = NSHostingView(rootView: ControlView(model: model))
        hosting.frame = NSRect(origin: .zero, size: size)
        // An offscreen window that is never ordered in: controls need a
        // window to draw, but nothing is shown.
        let window = NSWindow(contentRect: NSRect(origin: NSPoint(x: -20000, y: -20000), size: size),
                              styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        hosting.layoutSubtreeIfNeeded()
        pump(0.5)
        guard let bitmap = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else {
            return fail("could not create a bitmap")
        }
        hosting.cacheDisplay(in: hosting.bounds, to: bitmap)
        guard let png = bitmap.representation(using: .png, properties: [:]) else { return fail("PNG encoding failed") }
        do {
            try png.write(to: URL(fileURLWithPath: output))
        } catch {
            return fail(error.localizedDescription)
        }
        print("wrote \(output) (\(bitmap.pixelsWide)x\(bitmap.pixelsHigh))")
        return 0
    }

    // MARK: --ticktest

    private static func tickTest(options: Options) -> Int32 {
        guard let screen = NSScreen.main, let display = DisplayInfo.all().first(where: { $0.screen == screen }) else {
            return fail("no screen")
        }
        let seconds = options.double("--seconds", default: 2)
        let lock = UnfairLock()
        var targets: [CFTimeInterval] = []
        targets.reserveCapacity(Int(seconds * 250))
        var offMain = true
        let ticker = DisplayTicker(screen: screen, refreshHz: display.refreshHz, forceLegacy: options.has("--legacy")) { tick in
            lock.lock()
            targets.append(tick.targetTimestamp)
            if Thread.isMainThread { offMain = false }
            lock.unlock()
        }
        print("display link test: \(display.name), nominal \(display.refreshText), backend \(ticker.backend.rawValue), \(seconds) s")
        guard ticker.start() else { return fail("display link could not be started") }
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
        ticker.stop()
        lock.lock()
        let samples = targets
        lock.unlock()
        guard samples.count >= 3 else { return fail("only \(samples.count) callbacks in \(seconds) s") }
        let intervals = zip(samples.dropFirst(), samples).map { $0 - $1 }
        let mean = intervals.reduce(0, +) / Double(intervals.count)
        print(String(format: "  %d callbacks, %.2f Hz mean, interval min %.3f / mean %.3f / max %.3f ms, off main thread: %@",
                     samples.count, 1 / mean, (intervals.min() ?? 0) * 1000, mean * 1000, (intervals.max() ?? 0) * 1000,
                     offMain ? "yes" : "NO"))
        let countAfterStop = samples.count
        usleep(100_000)
        lock.lock()
        let late = targets.count - countAfterStop
        lock.unlock()
        print("  callbacks after stop(): \(late)")
        return late == 0 && offMain ? 0 : 1
    }

    // MARK: --enginetest

    private static func engineTest(path: String, options: Options) -> Int32 {
        guard let screen = NSScreen.main, let display = DisplayInfo.all().first(where: { $0.screen == screen }) else {
            return fail("no screen")
        }
        guard let device = MTLCreateSystemDefaultDevice() else { return fail("no Metal device") }
        let seconds = options.double("--seconds", default: 3)
        let fps = Int(options.double("--fps", default: 30))
        let hold = display.hold(forDataFPS: fps)
        // The layer is off screen, so any target size can be simulated.
        let (targetW, targetH) = options.displaySize ?? (display.pixelWidth, display.pixelHeight)
        do {
            let session = try TxSession.create(paths: [path], profile: options.value(after: "--profile") ?? Photon.defaultProfileName,
                                               displayWidth: targetW, displayHeight: targetH, rsParity: -1)
            let renderer = try QuadRenderer(device: device)
            // Same layer configuration as the real window, but the layer is
            // never put into a window, so nothing is shown.
            let layer = CAMetalLayer()
            MetalLayerSetup.configure(layer, device: device,
                                      pixelSize: CGSize(width: targetW, height: targetH),
                                      scale: CGFloat(display.scale))
            let engine = try TransmissionEngine(session: session, renderer: renderer, layer: layer, hold: hold,
                                                frameLimit: nil)
            print("engine test (no window): \(display.name) timing, \(targetW)x\(targetH) target @ \(display.refreshText),"
                + " region \(session.width)x\(session.height), \(fps) fps -> hold \(hold), \(seconds) s")
            engine.prime()
            guard engine.waitUntilPrimed(timeout: 5) else { return fail("the first frames were not ready in 5 s") }
            let ticker = DisplayTicker(screen: screen, refreshHz: display.refreshHz, forceLegacy: options.has("--legacy")) { tick in
                engine.tick(tick)
            }
            guard ticker.start() else { return fail("display link could not be started") }
            RunLoop.main.run(until: Date().addingTimeInterval(seconds))
            let snapshot = engine.snapshot()
            ticker.stop()
            engine.stop()
            let expected = snapshot.elapsed * display.effectiveFPS(forDataFPS: fps)
            print("  backend \(ticker.backend.rawValue)")
            print(String(format: "  refreshes %llu, data frames %llu (expected about %.0f), late frames %llu (+%llu refreshes), dropped refreshes %llu",
                         snapshot.refreshes, snapshot.dataFrames, expected, snapshot.lateFrames, snapshot.lateRefreshes,
                         snapshot.droppedRefreshes))
            print(String(format: "  measured %.2f data fps, %.2f Hz refresh, presentation timestamps: %@",
                         snapshot.measuredDataFPS, snapshot.measuredRefreshHz,
                         snapshot.presentationTimestampsAvailable ? "yes" : "no (layer is off screen)"))
            print(String(format: "  per data frame: pb_tx_render avg %.2f / max %.2f ms, texture upload avg %.2f / max %.2f ms, total avg %.2f / max %.2f ms (budget %.2f ms)",
                         snapshot.averageCoreMs, snapshot.maxCoreMs, snapshot.averageUploadMs, snapshot.maxUploadMs,
                         snapshot.averageRenderMs, snapshot.maxRenderMs, 1000 / display.effectiveFPS(forDataFPS: fps)))
            let ok = snapshot.dataFrames > 0 && !snapshot.renderFailed
            print(ok ? "ENGINETEST COMPLETED" : "ENGINETEST FAILED")
            return ok ? 0 : 1
        } catch {
            return fail(error.localizedDescription)
        }
    }

    // MARK: --transmit-test

    private static func transmitTest(profile: String, options: Options) -> Int32 {
        let app = NSApplication.shared
        app.setActivationPolicy(.regular) // as the real app: it has to be able to become active
        app.finishLaunching()
        let displays = DisplayInfo.all()
        let wantedID = options.value(after: "--display-id").flatMap(UInt32.init)
        guard let display = wantedID.flatMap({ id in displays.first { $0.id == id } }) ?? DisplayInfo.preferred(in: displays) else {
            return fail("no display")
        }
        // Never keep a coded frame on someone's screen for long.
        let seconds = min(5, max(0.5, options.double("--seconds", default: 3)))
        let fps = Int(options.double("--fps", default: 30))
        let requestedScale = Int(options.double("--scale", default: 0))
        let magnification = requestedScale > 0 ? requestedScale : max(1, Int(display.scale.rounded()))
        let freeze: UInt32? = options.has("--freeze") ? UInt32(max(0, options.double("--frame", default: 0))) : nil
        do {
            let session = try TxSession.createTestPattern(profile: profile,
                                                          displayWidth: display.pixelWidth / magnification,
                                                          displayHeight: display.pixelHeight / magnification,
                                                          rsParity: -1)
            let info = session.info
            print("transmit test: \(display.menuTitle), profile \(profile), pixel scale \(magnification)"
                + ", region \(info.width)x\(info.height) (on glass \(Int(info.width) * magnification)x\(Int(info.height) * magnification))"
                + ", module_px \(info.module_px) cell_px \(info.cell_px) modulation \(info.modulation) tiles \(info.tiles)"
                + ", \(fps) fps -> hold \(display.hold(forDataFPS: fps)), \(seconds) s"
                + (freeze.map { ", frozen on frame \($0)" } ?? "")
                + (options.has("--every-refresh") ? ", presenting every refresh" : ", presenting once per data frame"))
            if let origin = QuadRenderer.centredOrigin(regionWidth: session.width * magnification,
                                                       regionHeight: session.height * magnification,
                                                       targetWidth: display.pixelWidth, targetHeight: display.pixelHeight) {
                print("  region origin in backing pixels: x \(origin.x), y \(origin.y)")
            }
            if let dump = options.value(after: "--dump-frame") {
                let length = session.width * 4 * session.height
                let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: length)
                defer { buffer.deallocate() }
                let status = session.render(frame: freeze ?? 0, into: buffer, length: length, stride: session.width * 4)
                guard status == 0 else { return fail("pb_tx_render failed (\(status))") }
                try Data(bytesNoCopy: buffer, count: length, deallocator: .none).write(to: URL(fileURLWithPath: dump))
                print("  wrote frame \(freeze ?? 0) as \(session.width)x\(session.height) BGRA to \(dump)")
            }
            let controller = try TransmissionController(session: session, display: display, dataFPS: fps,
                                                        frameLimit: nil, magnification: magnification,
                                                        freezeFrame: freeze,
                                                        presentsEveryRefresh: options.has("--every-refresh"))
            var stoppedEarly: TransmissionController.StopReason?
            controller.onStopped = { stoppedEarly = $0 }
            // Whatever happens below, the process (and with it the window) goes away.
            DispatchQueue.global().asyncAfter(deadline: .now() + seconds + 4) {
                FileHandle.standardError.write(Data("error: watchdog exit\n".utf8))
                exit(3)
            }
            try controller.start()
            print("  SHOWN")
            fflush(stdout)
            let began = Date()
            var reported = false
            var midSnapshot: TransmissionEngine.Snapshot?
            while stoppedEarly == nil, Date().timeIntervalSince(began) < seconds {
                if let event = app.nextEvent(matching: .any, until: Date().addingTimeInterval(0.02), inMode: .default,
                                             dequeue: true) {
                    app.sendEvent(event)
                }
                if !reported, Date().timeIntervalSince(began) >= min(1.0, seconds / 2) {
                    reported = true
                    for line in controller.onScreenReport() { print("  " + line) }
                    print("  presentationOptions \(app.currentSystemPresentationOptions.rawValue)")
                    fflush(stdout)
                }
                if midSnapshot == nil, Date().timeIntervalSince(began) >= seconds - 0.1 {
                    midSnapshot = controller.snapshot() // rates over the last 1.5 s while still running
                }
            }
            controller.stop()
            let snapshot = controller.snapshot()
            let live = midSnapshot ?? snapshot
            if let stoppedEarly { print("  stopped early: \(stoppedEarly)") }
            print(String(format: "  elapsed %.3f s, refreshes %llu, data frames %llu (expected about %.0f), late frames %llu (+%llu refreshes), dropped refreshes %llu",
                         snapshot.elapsed, snapshot.refreshes, snapshot.dataFrames,
                         snapshot.elapsed * display.effectiveFPS(forDataFPS: fps), snapshot.lateFrames,
                         snapshot.lateRefreshes, snapshot.droppedRefreshes))
            print(String(format: "  measured (last 1.5 s) %.2f data fps, %.2f Hz refresh, presentation timestamps: %@, drawables presented %llu",
                         live.measuredDataFPS, live.measuredRefreshHz,
                         snapshot.presentationTimestampsAvailable ? "yes" : "NO", snapshot.presentedDrawables))
            print(String(format: "  display link: callback interval min %.3f / max %.3f ms, reported duration min %.3f / max %.3f ms",
                         snapshot.tickIntervalMinMs, snapshot.tickIntervalMaxMs, snapshot.tickDurationMinMs,
                         snapshot.tickDurationMaxMs))
            print(String(format: "  on glass: drawable interval min %.3f / mean %.3f / max %.3f ms; new data frame interval min %.3f / mean %.3f / max %.3f ms",
                         snapshot.presentIntervalMinMs, snapshot.presentIntervalMeanMs, snapshot.presentIntervalMaxMs,
                         snapshot.frameIntervalMinMs, snapshot.frameIntervalMeanMs, snapshot.frameIntervalMaxMs))
            print("  data-frame hold histogram (refreshes: count): "
                + snapshot.frameHoldHistogram.enumerated().filter { $0.element > 0 }
                    .map { "\($0.offset): \($0.element)" }.joined(separator: ", "))
            func histogram(_ values: [UInt64]) -> String {
                values.enumerated().filter { $0.element > 0 }
                    .map { String(format: "%.2f ms: %llu", Double($0.offset) * snapshot.tickDurationMinMs / 2, $0.element) }
                    .joined(separator: ", ")
            }
            print("  display-link callback interval histogram: " + histogram(snapshot.tickIntervalHistogram))
            print("  on-glass drawable interval histogram: " + histogram(snapshot.presentIntervalHistogram))
            print(String(format: "  display-link thread: nextDrawable() mean %.3f / max %.3f ms, whole callback mean %.3f / max %.3f ms",
                         snapshot.nextDrawableMeanMs, snapshot.nextDrawableMaxMs, snapshot.tickHandlerMeanMs,
                         snapshot.tickHandlerMaxMs))
            print(String(format: "  drawable latency (presentedTime - link targetTimestamp): mean %.3f ms, recent min %.3f ms; refreshes added to keep frames on the glass for their hold: %llu after a late drawable, %llu waiting for presentation feedback",
                         snapshot.presentLatencyMeanMs, snapshot.presentLatencyRecentMinMs,
                         snapshot.extraRefreshesLatePresent, snapshot.extraRefreshesUnconfirmed))
            print(String(format: "  per data frame: pb_tx_render avg %.2f / max %.2f ms, upload avg %.2f / max %.2f ms",
                         snapshot.averageCoreMs, snapshot.maxCoreMs, snapshot.averageUploadMs, snapshot.maxUploadMs))
            print("TRANSMITTEST DONE")
            return snapshot.renderFailed ? 1 : 0
        } catch {
            return fail(error.localizedDescription)
        }
    }
}
