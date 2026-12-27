#if DEBUG
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Debug-only tools: exercise the decoder without a camera.
struct DebugMenu: View {
    @Environment(ReceiverModel.self) private var model
    @State private var showPhotos = false
    @State private var showFiles = false
    @State private var photoItems: [PhotosPickerItem] = []

    var body: some View {
        Menu {
            Section("Decode without a camera") {
                Button("Decode images from Photos…", systemImage: "photo.on.rectangle") {
                    showPhotos = true
                }
                Button("Decode images from Files…", systemImage: "folder") {
                    showFiles = true
                }
            }
            Section("Self-check") {
                Button("Loopback transfer (files)", systemImage: "arrow.triangle.2.circlepath") {
                    model.runSelfTest(.files)
                }
                Button("Loopback test pattern", systemImage: "square.grid.3x3") {
                    model.runSelfTest(.testPattern)
                }
                Button("Link check", systemImage: "link") {
                    model.debugMessage = DebugTools.logLinkCheck()
                }
            }
        } label: {
            Image(systemName: "ladybug")
                .font(.body.weight(.medium))
                .frame(width: 44, height: 44)
                .foregroundStyle(.white)
                .background(.ultraThinMaterial, in: Circle())
        }
        .accessibilityLabel("Debug tools")
        .disabled(model.debugBusy)
        .photosPicker(isPresented: $showPhotos, selection: $photoItems, maxSelectionCount: 60, selectionBehavior: .ordered, matching: .images)
        .onChange(of: photoItems) { _, items in
            guard !items.isEmpty else { return }
            photoItems = []
            Task {
                var datas: [Data] = []
                for item in items {
                    if let data = try? await item.loadTransferable(type: Data.self) {
                        datas.append(data)
                    }
                }
                if datas.isEmpty {
                    model.debugMessage = "None of the selected photos could be loaded."
                } else {
                    model.decodeStillImages(datas)
                }
            }
        }
        .fileImporter(isPresented: $showFiles, allowedContentTypes: [.image], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls):
                let sorted = urls.sorted { $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending }
                var datas: [Data] = []
                for url in sorted {
                    let scoped = url.startAccessingSecurityScopedResource()
                    defer {
                        if scoped {
                            url.stopAccessingSecurityScopedResource()
                        }
                    }
                    if let data = try? Data(contentsOf: url) {
                        datas.append(data)
                    }
                }
                if datas.isEmpty {
                    model.debugMessage = "None of the selected files could be read."
                } else {
                    model.decodeStillImages(datas)
                }
            case .failure(let error):
                model.debugMessage = "File import failed: \(error.localizedDescription)"
            }
        }
    }
}
#endif
