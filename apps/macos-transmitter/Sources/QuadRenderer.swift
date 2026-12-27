import Metal

/// Draws the coded frame texture 1:1, centred, on a black target.
///
/// Byte fidelity is the whole point of this class, so every stage is chosen
/// to be the identity on 8-bit values:
///   * source texture and render target are both `.bgra8Unorm` (never the
///     `_srgb` variants, which would apply a transfer curve on read/write);
///   * the viewport is exactly the region rectangle in target pixels, so one
///     fragment covers one texel;
///   * the sampler is NEAREST, and the texture coordinate is derived from the
///     fragment's own pixel centre rather than from interpolated attributes;
///   * no blending, no multisampling, no dithering.
/// `--selftest` renders through this path into an offscreen texture and
/// compares the result with the core's output byte for byte.
final class QuadRenderer {
    struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    static let pixelFormat: MTLPixelFormat = .bgra8Unorm

    let device: MTLDevice
    let commandQueue: MTLCommandQueue
    private let pipeline: MTLRenderPipelineState
    private let sampler: MTLSamplerState
    private let passDescriptor = MTLRenderPassDescriptor()

    /// Integer pixel replication: every frame pixel is drawn as an `n`×`n`
    /// block of physical pixels (NEAREST, so still exact). 1 = one frame pixel
    /// per physical pixel. Used on Retina panels, whose pixels are too small
    /// for a phone camera to resolve individually.
    var magnification = 1

    private struct Uniforms {
        var origin: SIMD2<Float>
        var size: SIMD2<Float>
    }

    private static let shaderSource = """
    #include <metal_stdlib>
    using namespace metal;

    struct Uniforms { float2 origin; float2 size; };
    struct VertexOut { float4 position [[position]]; };

    vertex VertexOut pb_vertex(uint vid [[vertex_id]]) {
        VertexOut out;
        out.position = float4((vid & 1) ? 1.0 : -1.0, (vid & 2) ? 1.0 : -1.0, 0.0, 1.0);
        return out;
    }

    fragment float4 pb_fragment(VertexOut in [[stage_in]],
                                texture2d<float> frame [[texture(0)]],
                                sampler nearest [[sampler(0)]],
                                constant Uniforms &u [[buffer(0)]]) {
        // in.position.xy is the pixel centre (x + 0.5, y + 0.5) in target pixels.
        float2 uv = (in.position.xy - u.origin) / u.size;
        return float4(frame.sample(nearest, uv).rgb, 1.0);
    }
    """

    init(device: MTLDevice) throws {
        self.device = device
        guard let queue = device.makeCommandQueue() else {
            throw Failure(message: "Metal command queue could not be created.")
        }
        commandQueue = queue

        // Compiled from source at launch so the command-line self tests do not
        // depend on a metallib being present in the bundle.
        let library = try device.makeLibrary(source: Self.shaderSource, options: nil)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "pb_vertex")
        descriptor.fragmentFunction = library.makeFunction(name: "pb_fragment")
        descriptor.colorAttachments[0].pixelFormat = Self.pixelFormat
        descriptor.colorAttachments[0].isBlendingEnabled = false
        pipeline = try device.makeRenderPipelineState(descriptor: descriptor)

        let samplerDescriptor = MTLSamplerDescriptor()
        samplerDescriptor.minFilter = .nearest
        samplerDescriptor.magFilter = .nearest
        samplerDescriptor.mipFilter = .notMipmapped
        samplerDescriptor.sAddressMode = .clampToEdge
        samplerDescriptor.tAddressMode = .clampToEdge
        guard let sampler = device.makeSamplerState(descriptor: samplerDescriptor) else {
            throw Failure(message: "Metal sampler could not be created.")
        }
        self.sampler = sampler

        passDescriptor.colorAttachments[0].loadAction = .clear
        passDescriptor.colorAttachments[0].storeAction = .store
        passDescriptor.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 1)
    }

    /// A texture that holds one coded frame (`replace(region:…)` target).
    func makeFrameTexture(width: Int, height: Int) throws -> MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: Self.pixelFormat, width: width, height: height, mipmapped: false)
        descriptor.usage = .shaderRead
        descriptor.storageMode = .shared
        guard let texture = device.makeTexture(descriptor: descriptor) else {
            throw Failure(message: "Metal texture \(width)×\(height) could not be created.")
        }
        return texture
    }

    /// Top-left corner that centres a `width`×`height` region on a target, or
    /// nil if the region does not fit.
    static func centredOrigin(regionWidth: Int, regionHeight: Int, targetWidth: Int, targetHeight: Int) -> (x: Int, y: Int)? {
        guard regionWidth <= targetWidth, regionHeight <= targetHeight else { return nil }
        return ((targetWidth - regionWidth) / 2, (targetHeight - regionHeight) / 2)
    }

    /// Encodes one pass into `target`: clear to black, then (if `source` is
    /// given and fits) the source texture at 1:1, centred. Must be called from
    /// one thread at a time.
    func encode(into commandBuffer: MTLCommandBuffer, target: MTLTexture, source: MTLTexture?) {
        passDescriptor.colorAttachments[0].texture = target
        guard let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: passDescriptor) else { return }
        let (drawnWidth, drawnHeight) = ((source?.width ?? 0) * magnification, (source?.height ?? 0) * magnification)
        if let source,
           let origin = Self.centredOrigin(regionWidth: drawnWidth, regionHeight: drawnHeight,
                                           targetWidth: target.width, targetHeight: target.height) {
            encoder.setRenderPipelineState(pipeline)
            encoder.setViewport(MTLViewport(originX: Double(origin.x), originY: Double(origin.y),
                                            width: Double(drawnWidth), height: Double(drawnHeight),
                                            znear: 0, zfar: 1))
            encoder.setScissorRect(MTLScissorRect(x: origin.x, y: origin.y, width: drawnWidth, height: drawnHeight))
            var uniforms = Uniforms(origin: SIMD2(Float(origin.x), Float(origin.y)),
                                    size: SIMD2(Float(drawnWidth), Float(drawnHeight)))
            encoder.setFragmentBytes(&uniforms, length: MemoryLayout<Uniforms>.stride, index: 0)
            encoder.setFragmentTexture(source, index: 0)
            encoder.setFragmentSamplerState(sampler, index: 0)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }
        encoder.endEncoding()
        passDescriptor.colorAttachments[0].texture = nil
    }
}
