//! The one piece of GPU code in the transmitter: copy a CPU-rendered frame to
//! a render target, texel for pixel, without touching its byte values.
//!
//! # Why not egui's image path
//!
//! egui could show the frame as an image, but its wgpu renderer is built for
//! UI: textures are filtered through a sampler, multiplied by a vertex colour,
//! passed through gamma handling that depends on the swapchain format, and
//! (by default) dithered. None of that is specified to be byte-exact, and the
//! mapping from egui points to physical pixels goes through a floating-point
//! `pixels_per_point`. The receiver calibrates on pilot colours, but the
//! 64-colour profiles rely on evenly spaced levels, so "almost exact" is not
//! good enough.
//!
//! The transmission window therefore does not use egui at all. It is a plain
//! winit window with its own wgpu surface, and this module draws into it:
//!
//! * the frame lives in an `Rgba8Unorm` texture (no sRGB decode on read);
//! * the swapchain is an 8-bit `Unorm` format (no sRGB encode on write), so
//!   `byte -> byte/255 -> byte` is an exact round trip;
//! * the fragment shader uses `textureLoad` with integer coordinates derived
//!   from the fragment position. There is no sampler, hence no filtering and
//!   no way for a half-texel offset to creep in: fragment `(x, y)` reads texel
//!   `(x, y) - origin`, one texel per physical pixel;
//! * blending is off, alpha is forced to 1, and everything outside the frame
//!   rectangle is cleared to black.
//!
//! `--gpu-selftest` renders through this exact pipeline into an offscreen
//! target and compares the result with the source bytes.

use std::fmt::Write as _;

/// Texture format the frame is uploaded as when the target is a plain
/// `Unorm` format (the normal case).
const FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const SHADER: &str = r#"
struct Params {
    // top-left corner of the frame inside the render target, in pixels
    origin: vec2<i32>,
    _pad: vec2<i32>,
};

@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: Params;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // one triangle that covers the whole target; the scissor rectangle
    // restricts drawing to the frame
    let p = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // pos.xy is the pixel centre (x + 0.5, y + 0.5) in target pixels
    let texel = vec2<i32>(floor(pos.xy)) - params.origin;
    return vec4<f32>(textureLoad(frame_tex, texel, 0).rgb, 1.0);
}
"#;

/// Pick the swapchain format for byte-exact output: an 8-bit `Unorm` format
/// if the surface offers one. The boolean is `false` when only sRGB formats
/// are available and exactness then rests on the driver's sRGB round trip.
pub fn pick_surface_format(formats: &[wgpu::TextureFormat]) -> Option<(wgpu::TextureFormat, bool)> {
    use wgpu::TextureFormat as F;
    for want in [F::Bgra8Unorm, F::Rgba8Unorm] {
        if formats.contains(&want) {
            return Some((want, true));
        }
    }
    for want in [F::Bgra8UnormSrgb, F::Rgba8UnormSrgb] {
        if formats.contains(&want) {
            return Some((want, false));
        }
    }
    None
}

/// Where the frame goes inside a target of `target` pixels: centred, with the
/// offset rounded down to whole pixels. Negative when the frame is larger
/// than the target (it is then cropped symmetrically).
pub fn centred_origin(target: (u32, u32), frame: (u32, u32)) -> (i32, i32) {
    let centre = |t: u32, f: u32| ((t as i64 - f as i64).div_euclid(2)) as i32;
    (centre(target.0, frame.0), centre(target.1, frame.1))
}

/// Draws one frame texture 1:1 into a render target.
pub struct Blitter {
    pipeline: wgpu::RenderPipeline,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    params: wgpu::Buffer,
    frame: (u32, u32),
    origin: (i32, i32),
    target: (u32, u32),
}

impl Blitter {
    /// `target_format` is the format of the views passed to [`draw`](Self::draw).
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, frame: (u32, u32)) -> Blitter {
        // If the target encodes sRGB on write, decode on read so the two
        // cancel; otherwise keep everything linear/"Unorm" end to end.
        let frame_format = if target_format.is_srgb() { FRAME_FORMAT.add_srgb_suffix() } else { FRAME_FORMAT };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("photon frame"),
            size: wgpu::Extent3d { width: frame.0, height: frame.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: frame_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("photon blit params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("photon blit layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("photon blit bindings"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: params.as_entire_binding() },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("photon blit shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("photon blit pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("photon blit pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                // no blending: the shader output replaces the target
                targets: &[Some(wgpu::ColorTargetState { format: target_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Blitter { pipeline, texture, bind_group, params, frame, origin: (0, 0), target: (0, 0) }
    }

    /// Tell the blitter how large the render target is. Recomputes where the
    /// frame sits; returns that origin.
    pub fn set_target_size(&mut self, queue: &wgpu::Queue, target: (u32, u32)) -> (i32, i32) {
        self.target = target;
        self.origin = centred_origin(target, self.frame);
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&self.origin.0.to_ne_bytes());
        bytes[4..8].copy_from_slice(&self.origin.1.to_ne_bytes());
        queue.write_buffer(&self.params, 0, &bytes);
        self.origin
    }

    /// `true` if the whole frame is visible inside the target.
    pub fn fits(&self) -> bool {
        self.frame.0 <= self.target.0 && self.frame.1 <= self.target.1
    }

    /// Replace the frame texture's contents (`width * height * 4` bytes, RGBA).
    pub fn upload(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        debug_assert_eq!(rgba.len(), self.frame.0 as usize * self.frame.1 as usize * 4);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.frame.0 * 4), rows_per_image: Some(self.frame.1) },
            wgpu::Extent3d { width: self.frame.0, height: self.frame.1, depth_or_array_layers: 1 },
        );
    }

    /// Clear `target` to black and draw the frame at its origin.
    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("photon blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        // visible part of the frame rectangle
        let x0 = self.origin.0.max(0) as u32;
        let y0 = self.origin.1.max(0) as u32;
        let x1 = ((self.origin.0 as i64 + self.frame.0 as i64).min(self.target.0 as i64)).max(0) as u32;
        let y1 = ((self.origin.1 as i64 + self.frame.1 as i64).min(self.target.1 as i64)).max(0) as u32;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Backends to initialise. Direct3D 12 on Windows (DXGI flip-model swapchain,
/// well-defined colour space behaviour), the platform default elsewhere.
/// `WGPU_BACKEND` overrides the choice for troubleshooting.
pub fn backends() -> wgpu::Backends {
    let default = if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::PRIMARY };
    wgpu::Backends::from_env().unwrap_or(default)
}

pub fn new_instance() -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends();
    wgpu::Instance::new(desc)
}

/// Adapter and device for the blit. The integrated GPU is preferred: on
/// laptops it is the one wired to the built-in panel, and a blit needs no
/// horsepower.
pub fn request_device(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: surface,
        ..Default::default()
    }))
    .map_err(|e| format!("no usable graphics adapter: {e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("photon transmitter"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .map_err(|e| format!("could not open the graphics device: {e}"))?;
    Ok((adapter, device, queue))
}

pub fn adapter_label(adapter: &wgpu::Adapter) -> String {
    let info = adapter.get_info();
    format!("{} ({:?})", info.name, info.backend)
}

/// Render `frame` (RGBA bytes, `frame_size`) centred into an offscreen target
/// of `target_size` and `format`, read the target back and compare it with
/// the source. Returns the number of differing pixels.
fn offscreen_mismatches(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    frame: &[u8],
    frame_size: (u32, u32),
    target_size: (u32, u32),
) -> Result<u64, String> {
    let mut blitter = Blitter::new(device, format, frame_size);
    let origin = blitter.set_target_size(queue, target_size);
    blitter.upload(queue, frame);

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("selftest target"),
        size: wgpu::Extent3d { width: target_size.0, height: target_size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let row = (target_size.0 * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("selftest readback"),
        size: row as u64 * target_size.1 as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("selftest") });
    blitter.draw(&mut encoder, &view);
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(target_size.1) },
        },
        wgpu::Extent3d { width: target_size.0, height: target_size.1, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);

    let (tx, rx) = std::sync::mpsc::channel();
    readback.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("device poll failed: {e}"))?;
    rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("readback failed: {e}"))?;
    let data = readback.get_mapped_range(..).map_err(|e| format!("readback failed: {e}"))?;

    // channel order of the target format in memory
    let bgra = matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
    let mut mismatches = 0u64;
    for y in 0..target_size.1 {
        let line = &data[(y * row) as usize..(y * row + target_size.0 * 4) as usize];
        for x in 0..target_size.0 {
            let got = &line[(x * 4) as usize..(x * 4 + 4) as usize];
            let (fx, fy) = (x as i64 - origin.0 as i64, y as i64 - origin.1 as i64);
            let inside = fx >= 0 && fy >= 0 && fx < frame_size.0 as i64 && fy < frame_size.1 as i64;
            let want: [u8; 4] = if inside {
                let i = (fy as usize * frame_size.0 as usize + fx as usize) * 4;
                let (r, g, b) = (frame[i], frame[i + 1], frame[i + 2]);
                if bgra { [b, g, r, 255] } else { [r, g, b, 255] }
            } else {
                [0, 0, 0, 255]
            };
            if got != want {
                mismatches += 1;
            }
        }
    }
    Ok(mismatches)
}

/// `--gpu-selftest`: push real frames (and a ramp of all 256 levels per
/// channel) through the presentation pipeline into offscreen targets and
/// check that every byte arrives unchanged, at the right place. Opens no
/// window. Returns the report and whether everything matched.
pub fn selftest() -> Result<(String, bool), String> {
    use crate::session::{render_frame, PrepRequest, SourceKind};
    use photon_codec::Profile;

    let instance = new_instance();
    let (adapter, device, queue) = request_device(&instance, None)?;
    let mut report = String::new();
    let _ = writeln!(report, "adapter           : {}", adapter_label(&adapter));

    // (label, rgba bytes, size)
    let mut frames: Vec<(String, Vec<u8>, (u32, u32))> = Vec::new();
    for profile in [Profile::BALANCED, Profile::EXTREME] {
        let req = PrepRequest { source: SourceKind::TestPattern, paths: Vec::new(), profile, parity: None, display: (1920, 1080), session_id: Some(0x5042_0001) };
        let tx = req.build()?;
        let size = (tx.info().width, tx.info().height);
        frames.push((format!("{} frame 0", profile.name), render_frame(&tx, 0), size));
    }
    // every level of every channel, in three phases so that neighbouring
    // pixels differ in all channels
    let (rw, rh) = (256u32, 3u32);
    let mut ramp = Vec::with_capacity((rw * rh * 4) as usize);
    for y in 0..rh {
        for x in 0..rw {
            let v = x as u8;
            ramp.extend_from_slice(&match y {
                0 => [v, 255 - v, v.wrapping_mul(7), 255],
                1 => [255 - v, v.wrapping_mul(13), v, 255],
                _ => [v.wrapping_mul(29), v, 255 - v, 255],
            });
        }
    }
    frames.push(("256-level ramp".into(), ramp, (rw, rh)));

    let mut all_ok = true;
    for format in [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm] {
        for (label, frame, size) in &frames {
            // exact fit, and a larger target with odd margins (centring)
            for target in [*size, (size.0 + 7, size.1 + 5)] {
                let bad = offscreen_mismatches(&device, &queue, format, frame, *size, target)?;
                all_ok &= bad == 0;
                let _ = writeln!(
                    report,
                    "{:<17} : {format:?} target {}x{}: {}",
                    label,
                    target.0,
                    target.1,
                    if bad == 0 { "byte-exact".to_string() } else { format!("{bad} PIXELS DIFFER") }
                );
            }
        }
    }
    // Informational: the fallback used only if a surface offers nothing but
    // sRGB formats (sRGB texture -> sRGB target). Not part of the verdict.
    let (label, frame, size) = &frames[frames.len() - 1];
    let bad = offscreen_mismatches(&device, &queue, wgpu::TextureFormat::Bgra8UnormSrgb, frame, *size, *size)?;
    let _ = writeln!(
        report,
        "{:<17} : Bgra8UnormSrgb fallback path: {} (informational)",
        label,
        if bad == 0 { "byte-exact on this adapter".to_string() } else { format!("{bad} pixels differ on this adapter") }
    );
    let _ = writeln!(report, "gpu selftest      : {}", if all_ok { "ok" } else { "FAILED" });
    Ok((report, all_ok))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormat as F;

    #[test]
    fn unorm_formats_win_over_srgb() {
        assert_eq!(pick_surface_format(&[F::Bgra8UnormSrgb, F::Bgra8Unorm, F::Rgba16Float]), Some((F::Bgra8Unorm, true)));
        assert_eq!(pick_surface_format(&[F::Rgba8UnormSrgb, F::Rgba8Unorm]), Some((F::Rgba8Unorm, true)));
        assert_eq!(pick_surface_format(&[F::Bgra8UnormSrgb, F::Rgba16Float]), Some((F::Bgra8UnormSrgb, false)));
        assert_eq!(pick_surface_format(&[F::Rgba16Float]), None);
    }

    #[test]
    fn frames_are_centred_on_whole_pixels() {
        assert_eq!(centred_origin((1920, 1080), (1920, 1080)), (0, 0));
        assert_eq!(centred_origin((2560, 1600), (2560, 1440)), (0, 80));
        assert_eq!(centred_origin((1927, 1085), (1920, 1080)), (3, 2));
        // a frame larger than the target is cropped symmetrically
        assert_eq!(centred_origin((1280, 720), (1920, 1080)), (-320, -180));
    }
}
