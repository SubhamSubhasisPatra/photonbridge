import QuickLook
import SwiftUI
import UIKit

/// A request to preview one file out of a transfer.
struct FilePreviewRequest: Identifiable {
    let id = UUID()
    let url: URL
}

/// The files of one received transfer: QuickLook on tap, share per file.
/// Used as a list section inside the results and history screens; the
/// enclosing list presents the preview (see `filePreviewSheet`).
struct TransferFilesSection: View {
    let folder: URL
    @Binding var preview: FilePreviewRequest?
    @State private var files: [ReceivedFile]?

    var body: some View {
        Section {
            if let files {
                if files.isEmpty {
                    Text("This folder contains no files.")
                        .foregroundStyle(.secondary)
                }
                ForEach(files) { file in
                    HStack(spacing: 10) {
                        Button {
                            preview = FilePreviewRequest(url: file.url)
                        } label: {
                            HStack(spacing: 10) {
                                Image(systemName: "doc")
                                    .foregroundStyle(.secondary)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(file.name)
                                        .foregroundStyle(.primary)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Text(file.directory.isEmpty ? TransferStore.byteText(file.size) : "\(file.directory) · \(TransferStore.byteText(file.size))")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                        .truncationMode(.head)
                                }
                                Spacer(minLength: 0)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        ShareLink(item: file.url) {
                            Image(systemName: "square.and.arrow.up")
                        }
                        .buttonStyle(.borderless)
                        .accessibilityLabel("Share \(file.name)")
                    }
                }
            } else {
                ProgressView()
            }
        } header: {
            Text(files.map { "Files (\($0.count))" } ?? "Files")
        } footer: {
            Text("Also in the Files app: On My iPhone › PhotonBridge › \(folder.lastPathComponent)")
        }
        .task(id: folder) {
            let folder = folder
            files = await Task.detached { TransferStore.files(in: folder) }.value
        }
    }
}

/// Share the whole folder and jump to it in the Files app.
struct TransferFolderActions: View {
    let folder: URL
    @Environment(\.openURL) private var openURL

    var body: some View {
        Section {
            ShareLink(item: folder) {
                Label("Share folder", systemImage: "square.and.arrow.up")
            }
            if let url = TransferStore.filesAppURL(for: folder) {
                Button {
                    openURL(url)
                } label: {
                    Label("Show in Files", systemImage: "folder")
                }
            }
        }
    }
}

extension View {
    /// Presents QuickLook for a `FilePreviewRequest` in its own sheet.
    func filePreviewSheet(_ request: Binding<FilePreviewRequest?>) -> some View {
        sheet(item: request) { item in
            FilePreviewScreen(request: item)
                .preferredColorScheme(.dark)
        }
    }
}

private struct FilePreviewScreen: View {
    let request: FilePreviewRequest
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            QuickLookController(url: request.url)
                .ignoresSafeArea(edges: .bottom)
                .navigationTitle(request.url.lastPathComponent)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Done") { dismiss() }
                    }
                    ToolbarItem(placement: .primaryAction) {
                        ShareLink(item: request.url)
                    }
                }
        }
    }
}

/// `QLPreviewController` showing one received file.
private struct QuickLookController: UIViewControllerRepresentable {
    let url: URL

    func makeCoordinator() -> Coordinator {
        Coordinator(url: url)
    }

    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }

    func updateUIViewController(_ controller: QLPreviewController, context: Context) {}

    @MainActor
    final class Coordinator: NSObject, QLPreviewControllerDataSource {
        let url: URL

        init(url: URL) {
            self.url = url
        }

        func numberOfPreviewItems(in controller: QLPreviewController) -> Int {
            1
        }

        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> any QLPreviewItem {
            url as NSURL
        }
    }
}
