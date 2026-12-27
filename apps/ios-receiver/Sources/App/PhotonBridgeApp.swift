import SwiftUI

@main
struct PhotonBridgeApp: App {
    @State private var model = ReceiverModel()

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environment(model)
        }
    }
}
