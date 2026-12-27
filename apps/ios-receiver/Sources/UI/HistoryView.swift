import SwiftUI

/// Previously received transfers (folders in Documents), with delete.
struct HistoryView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var records: [TransferRecord]?
    @State private var pendingDelete: TransferRecord?
    @State private var errorText: String?
    @State private var preview: FilePreviewRequest?

    var body: some View {
        NavigationStack {
            List {
                if let records {
                    if records.isEmpty {
                        ContentUnavailableView("Nothing received yet", systemImage: "tray", description: Text("Completed transfers are kept here and in the Files app under On My iPhone › PhotonBridge."))
                    }
                    ForEach(records) { record in
                        NavigationLink(value: record) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(record.name)
                                    .font(.body.monospaced())
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                Text("\(record.fileCount) files · \(TransferStore.byteText(record.totalBytes)) · \(record.date.formatted(date: .abbreviated, time: .shortened))")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                            Button("Delete", systemImage: "trash", role: .destructive) {
                                pendingDelete = record
                            }
                        }
                    }
                } else {
                    ProgressView()
                }
                if let errorText {
                    Text(errorText)
                        .foregroundStyle(.red)
                }
            }
            .navigationTitle("History")
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(for: TransferRecord.self) { record in
                List {
                    TransferFolderActions(folder: record.url)
                    TransferFilesSection(folder: record.url, preview: $preview)
                }
                .filePreviewSheet($preview)
                .navigationTitle(record.name)
                .navigationBarTitleDisplayMode(.inline)
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .confirmationDialog(
                "Delete this transfer?", isPresented: Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } }),
                titleVisibility: .visible, presenting: pendingDelete
            ) { record in
                Button("Delete \(record.fileCount) files", role: .destructive) {
                    delete(record)
                }
            } message: { record in
                Text("\(record.name) and its \(record.fileCount) files are removed from this iPhone. This cannot be undone.")
            }
            .task {
                await reload()
            }
        }
    }

    private func reload() async {
        records = await Task.detached { TransferStore.history() }.value
    }

    private func delete(_ record: TransferRecord) {
        do {
            try TransferStore.delete(record)
            errorText = nil
        } catch {
            errorText = "Could not delete \(record.name): \(error.localizedDescription)"
        }
        Task { await reload() }
    }
}
