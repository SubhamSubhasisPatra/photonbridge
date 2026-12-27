import Foundation
import PhotonCore

/// Thin Swift layer over the C interface in `photon.h`. Everything about the
/// protocol (packing, FEC, framing, pixel rendering) lives in Rust behind it.
enum Photon {
    struct Profile: Identifiable, Hashable {
        let name: String
        let summary: String
        var id: String { name }
    }

    struct ScanSummary: Equatable {
        var files: UInt64 = 0
        var dirs: UInt64 = 0
        var bytes: UInt64 = 0
    }

    /// The profile a first link starts with: black and white cells of 4/3
    /// module (8 screen pixels on a 1920 × 1080 display, 12 on a Retina
    /// MacBook panel at 2× pixel scale). "safe" (2 modules) is the fallback.
    static let defaultProfileName = "sturdy"

    static var version: String {
        guard let v = pb_version() else { return "?" }
        return String(cString: v)
    }

    static let profiles: [Profile] = (0..<pb_profile_count()).compactMap { index in
        guard let name = pb_profile_name(index) else { return nil }
        let summary = pb_profile_summary(index).map { String(cString: $0) } ?? ""
        return Profile(name: String(cString: name), summary: summary)
    }

    /// Quick pre-flight count of what `paths` contain. Walks directories, so
    /// call it off the main thread. Returns nil if the core reports an error.
    static func scan(paths: [String]) -> ScanSummary? {
        if paths.isEmpty { return ScanSummary() }
        var summary = ScanSummary()
        let status = withCStringArray(paths) { pointer, count in
            pb_scan(pointer, count, &summary.files, &summary.dirs, &summary.bytes)
        }
        return status == 0 ? summary : nil
    }
}

struct PhotonError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

/// Owns one `PbTx` handle. `render` is thread-safe (the core serialises
/// renders internally), and the handle is freed when the last reference goes.
final class TxSession: @unchecked Sendable {
    let handle: OpaquePointer
    let info: PbTxInfo
    let isTestPattern: Bool

    private init(handle: OpaquePointer, isTestPattern: Bool) {
        self.handle = handle
        self.isTestPattern = isTestPattern
        var info = PbTxInfo()
        pb_tx_info(handle, &info)
        self.info = info
    }

    deinit {
        pb_tx_free(handle)
    }

    var width: Int { Int(info.width) }
    var height: Int { Int(info.height) }
    var sessionIDHex: String { String(format: "%08X", info.session_id) }

    /// Packs `paths` and prepares the fountain stream. Blocking: seconds for
    /// large inputs, and it cannot be cancelled once started.
    static func create(paths: [String], profile: String, displayWidth: Int, displayHeight: Int,
                       rsParity: Int32) throws -> TxSession {
        guard !paths.isEmpty else { throw PhotonError(message: "No files selected.") }
        var err = [CChar](repeating: 0, count: 512)
        let handle = withCStringArray(paths) { pointer, count in
            profile.withCString { profileC in
                pb_tx_create(pointer, count, profileC, UInt32(displayWidth), UInt32(displayHeight), rsParity,
                             true, &err, err.count)
            }
        }
        guard let handle else { throw PhotonError(message: errorText(err)) }
        return TxSession(handle: handle, isTestPattern: false)
    }

    /// Channel-measurement stream: verifiable test tiles, no files.
    static func createTestPattern(profile: String, displayWidth: Int, displayHeight: Int,
                                  rsParity: Int32) throws -> TxSession {
        var err = [CChar](repeating: 0, count: 512)
        let handle = profile.withCString { profileC in
            pb_tx_create_test(profileC, UInt32(displayWidth), UInt32(displayHeight), rsParity, true, &err, err.count)
        }
        guard let handle else { throw PhotonError(message: errorText(err)) }
        return TxSession(handle: handle, isTestPattern: true)
    }

    /// Renders data frame `frame` as `height` rows of `width * 4` BGRA bytes.
    @discardableResult
    func render(frame: UInt32, into buffer: UnsafeMutablePointer<UInt8>, length: Int, stride: Int) -> Int32 {
        pb_tx_render(handle, frame, buffer, length, stride)
    }

    private static func errorText(_ buffer: [CChar]) -> String {
        let text = String(cString: buffer)
        return text.isEmpty ? "The transmission could not be prepared." : text
    }
}

/// Calls `body` with a C `const char *const *` view of `strings`.
private func withCStringArray<R>(_ strings: [String],
                                 _ body: (UnsafePointer<UnsafePointer<CChar>?>, Int) -> R) -> R {
    let owned: [UnsafeMutablePointer<CChar>?] = strings.map { strdup($0) }
    defer { owned.forEach { free($0) } }
    let pointers: [UnsafePointer<CChar>?] = owned.map { UnsafePointer($0) }
    return pointers.withUnsafeBufferPointer { buffer in
        // `strings` is never empty here; both callers return early for that.
        body(buffer.baseAddress!, buffer.count)
    }
}
