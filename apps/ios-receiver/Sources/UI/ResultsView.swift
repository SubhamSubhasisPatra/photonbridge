import SwiftUI

/// Shown only for a transfer the decoder reported as complete, i.e. after
/// every file's SHA-256 was verified.
struct ResultsView: View {
    @Environment(ReceiverModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let transfer: CompletedTransfer
    @State private var celebrate = false
    @State private var preview: FilePreviewRequest?

    var body: some View {
        let status = transfer.status
        NavigationStack {
            List {
                Section {
                    VStack(spacing: 8) {
                        Image(systemName: "checkmark.seal.fill")
                            .font(.system(size: 56))
                            .foregroundStyle(.green)
                            .symbolEffect(.bounce, value: celebrate)
                        Text("Transfer verified")
                            .font(.title2.weight(.semibold))
                        Text(transfer.message)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 8)
                    .listRowBackground(Color.clear)
                }

                if transfer.isSynthetic {
                    Section {
                        Label("Loopback self-test: the frames never left this device and carry synthetic 60 fps timestamps. The rates below are not measurements of an optical link.", systemImage: "exclamationmark.triangle")
                            .font(.footnote)
                            .foregroundStyle(.yellow)
                    }
                }

                Section(transfer.isSynthetic ? "Self-test figures" : "Measured") {
                    LabeledContent("Files", value: "\(status.files)")
                    LabeledContent("Bytes", value: "\(status.fileBytes) (\(Format.bytes(status.fileBytes)))")
                    LabeledContent("Transfer seconds", value: Format.seconds(status.transferSeconds))
                    LabeledContent("Transport Mbit/s", value: Format.megabits(status.transportBitsPerSecond))
                    LabeledContent("Verified goodput Mbit/s", value: Format.megabits(status.goodputBitsPerSecond))
                    LabeledContent("Verification and writing", value: Format.seconds(status.verifySeconds))
                    LabeledContent("Session", value: status.sessionHex)
                }
                .monospacedDigit()

                TransferFolderActions(folder: transfer.folder)
                TransferFilesSection(folder: transfer.folder, preview: $preview)
            }
            .filePreviewSheet($preview)
            .navigationTitle("Received")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                }
            }
            .safeAreaInset(edge: .bottom) {
                Button {
                    model.receiveAnother()
                } label: {
                    Label("Receive another", systemImage: "arrow.clockwise")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .padding(.horizontal)
                .padding(.vertical, 8)
                .background(.bar)
            }
        }
        .interactiveDismissDisabled()
        .onAppear {
            celebrate = true
        }
    }
}
