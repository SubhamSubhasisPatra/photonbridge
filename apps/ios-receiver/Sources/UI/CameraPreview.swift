import AVFoundation
import SwiftUI
import UIKit

/// Outline drawn over the preview while the decoder is locked.
struct LockOverlay: Equatable {
    /// TL, TR, BR, BL as capture-device points (0...1 of the unrotated buffer).
    var corners: [CGPoint]
    /// Green when tiles decode, yellow when locked but nothing decodes.
    var decoding: Bool
}

/// Live camera preview with the finder outline on top.
struct CameraPreview: UIViewRepresentable {
    let session: AVCaptureSession
    let overlay: LockOverlay?
    /// Changes whenever the capture connection may have been rebuilt.
    let configurationToken: Int

    func makeUIView(context: Context) -> PreviewUIView {
        let view = PreviewUIView()
        view.previewLayer.session = session
        view.previewLayer.videoGravity = .resizeAspect // the whole sensor frame stays visible
        return view
    }

    func updateUIView(_ view: PreviewUIView, context: Context) {
        view.bindRotationIfNeeded()
        view.overlay = overlay
    }
}

final class PreviewUIView: UIView {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }

    var previewLayer: AVCaptureVideoPreviewLayer {
        // swiftlint:disable:next force_cast
        layer as! AVCaptureVideoPreviewLayer
    }

    var overlay: LockOverlay? {
        didSet {
            if overlay != oldValue {
                redrawOverlay()
            }
        }
    }

    private let outline = CAShapeLayer()
    private let cornerDots = CAShapeLayer()
    private var rotationCoordinator: AVCaptureDevice.RotationCoordinator?
    private var rotationObservation: NSKeyValueObservation?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .black
        outline.fillColor = UIColor.clear.cgColor
        outline.lineWidth = 3
        outline.lineJoin = .round
        cornerDots.strokeColor = UIColor.clear.cgColor
        layer.addSublayer(outline)
        layer.addSublayer(cornerDots)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not used")
    }

    /// Keeps the preview upright in every interface orientation. Only the
    /// preview connection is rotated; the data output stays unrotated.
    func bindRotationIfNeeded() {
        if rotationCoordinator == nil, let device = CaptureController.mainCamera() {
            let coordinator = AVCaptureDevice.RotationCoordinator(device: device, previewLayer: previewLayer)
            rotationCoordinator = coordinator
            rotationObservation = coordinator.observe(\.videoRotationAngleForHorizonLevelPreview, options: [.new]) { [weak self] _, change in
                guard let angle = change.newValue else { return }
                Task { @MainActor in
                    self?.applyRotation(angle)
                }
            }
        }
        if let coordinator = rotationCoordinator {
            applyRotation(coordinator.videoRotationAngleForHorizonLevelPreview)
        }
    }

    private func applyRotation(_ angle: CGFloat) {
        guard let connection = previewLayer.connection, connection.isVideoRotationAngleSupported(angle) else { return }
        if connection.videoRotationAngle != angle {
            connection.videoRotationAngle = angle
            redrawOverlay()
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        outline.frame = bounds
        cornerDots.frame = bounds
        if let coordinator = rotationCoordinator {
            applyRotation(coordinator.videoRotationAngleForHorizonLevelPreview)
        }
        redrawOverlay()
    }

    private func redrawOverlay() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        guard let overlay, overlay.corners.count == 4, previewLayer.connection != nil else {
            outline.path = nil
            cornerDots.path = nil
            return
        }
        // Capture-device points -> layer points; this accounts for the
        // preview's rotation, gravity and letterboxing.
        let points = overlay.corners.map { previewLayer.layerPointConverted(fromCaptureDevicePoint: $0) }
        let path = UIBezierPath()
        path.move(to: points[0])
        for point in points.dropFirst() {
            path.addLine(to: point)
        }
        path.close()
        let color = overlay.decoding ? UIColor.systemGreen : UIColor.systemYellow
        outline.strokeColor = color.cgColor
        outline.path = path.cgPath

        let dots = UIBezierPath()
        for point in points {
            dots.append(UIBezierPath(ovalIn: CGRect(x: point.x - 5, y: point.y - 5, width: 10, height: 10)))
        }
        // The first corner (top-left of the transmitted frame) is marked larger.
        dots.append(UIBezierPath(ovalIn: CGRect(x: points[0].x - 9, y: points[0].y - 9, width: 18, height: 18)))
        cornerDots.fillColor = color.withAlphaComponent(0.9).cgColor
        cornerDots.path = dots.cgPath
    }
}
