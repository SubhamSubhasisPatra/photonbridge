import Foundation

struct ReceivedFile: Identifiable, Hashable, Sendable {
    let url: URL
    /// Path below the transfer folder, e.g. "project/docs/notes.md".
    let relativePath: String
    let size: Int64

    var id: URL { url }
    var name: String { url.lastPathComponent }
    var directory: String {
        let parent = (relativePath as NSString).deletingLastPathComponent
        return parent
    }
}

struct TransferRecord: Identifiable, Hashable, Sendable {
    let url: URL
    let name: String
    let date: Date
    let fileCount: Int
    let totalBytes: Int64

    var id: URL { url }
}

/// Received transfers live directly in the app's Documents directory, one
/// `PhotonBridge-<session hex>` folder each (written by the Rust core), so
/// they show up in Files under On My iPhone > PhotonBridge.
enum TransferStore {
    static let folderPrefix = "PhotonBridge-"

    static var outputDirectory: URL {
        FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
    }

    /// Every regular file below `root`, sorted by relative path.
    static func files(in root: URL) -> [ReceivedFile] {
        let fm = FileManager.default
        let base = root.standardizedFileURL.path(percentEncoded: false)
        guard let walker = fm.enumerator(at: root, includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey], options: []) else {
            return []
        }
        var out: [ReceivedFile] = []
        while let item = walker.nextObject() as? URL {
            guard let values = try? item.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]), values.isRegularFile == true else { continue }
            var relative = item.standardizedFileURL.path(percentEncoded: false)
            if relative.hasPrefix(base) {
                relative.removeFirst(base.count)
            }
            while relative.hasPrefix("/") {
                relative.removeFirst()
            }
            out.append(ReceivedFile(url: item, relativePath: relative, size: Int64(values.fileSize ?? 0)))
        }
        return out.sorted { $0.relativePath.localizedStandardCompare($1.relativePath) == .orderedAscending }
    }

    /// Previously received transfers, newest first.
    static func history() -> [TransferRecord] {
        let fm = FileManager.default
        let keys: [URLResourceKey] = [.isDirectoryKey, .contentModificationDateKey, .creationDateKey]
        guard let entries = try? fm.contentsOfDirectory(at: outputDirectory, includingPropertiesForKeys: keys, options: [.skipsHiddenFiles]) else {
            return []
        }
        var out: [TransferRecord] = []
        for entry in entries where entry.lastPathComponent.hasPrefix(folderPrefix) {
            guard let values = try? entry.resourceValues(forKeys: Set(keys)), values.isDirectory == true else { continue }
            let contents = files(in: entry)
            out.append(TransferRecord(
                url: entry, name: entry.lastPathComponent,
                date: values.creationDate ?? values.contentModificationDate ?? .distantPast,
                fileCount: contents.count, totalBytes: contents.reduce(0) { $0 + $1.size }))
        }
        return out.sorted { $0.date > $1.date }
    }

    static func delete(_ record: TransferRecord) throws {
        // Only ever remove a transfer folder that sits directly in Documents.
        let parent = record.url.deletingLastPathComponent().standardizedFileURL
        guard parent == outputDirectory.standardizedFileURL, record.url.lastPathComponent.hasPrefix(folderPrefix) else {
            throw CocoaError(.fileWriteNoPermission)
        }
        try FileManager.default.removeItem(at: record.url)
    }

    static func byteText(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    /// `shareddocuments:` opens the Files app at a path inside the app's
    /// Documents directory.
    static func filesAppURL(for folder: URL) -> URL? {
        var components = URLComponents()
        components.scheme = "shareddocuments"
        components.host = ""
        components.path = folder.path(percentEncoded: false)
        return components.url
    }
}
