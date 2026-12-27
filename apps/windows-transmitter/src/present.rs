//! The presentation thread: owns the transmission window's swapchain and
//! shows one data frame every `hold` display refreshes.
//!
//! Pacing comes from the swapchain itself. It is configured with
//! `PresentMode::Fifo` (vsync, no tearing, no dropped presents), so acquiring
//! the next back buffer blocks until the display has consumed one: each trip
//! around the loop is one refresh. The thread is separate from the UI thread
//! so that nothing the control window does (repaints, file dialogs, layout)
//! can delay a present.
//!
//! Steady state allocates nothing on this side: one pixel buffer and one
//! scratch are created up front and reused. The frame for the *next* data
//! slot is rendered right after the current one has been handed to the GPU,
//! i.e. during the time the thread would otherwise spend waiting for vsync.

use crate::gpu::{self, Blitter};
use crate::keepawake::{self, KeepAwake};
use crate::link::{EndReport, LiveStats, StopReason, SurfaceFacts};
use photon_renderer::TxSession;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Intervals ignored by the late-frame counter while the swapchain queue
/// fills and the compositor settles.
const WARMUP_REFRESHES: u64 = 8;

/// A present interval longer than this many refresh periods is a late frame.
///
/// The interval is measured where the swapchain hands out the next back
/// buffer. That is the vsync-paced point of the loop, but with two images
/// queued it can jitter without a refresh actually being missed, so the
/// count is an indicator of hitches, not an exact tally of repeated
/// refreshes (wgpu exposes no presentation feedback to count those). A
/// repeated refresh costs time only: the stream is a fountain code and no
/// particular frame has to be seen.
const LATE_FACTOR: f64 = 1.5;

pub struct PresentParams {
    pub session: Arc<TxSession>,
    /// Refreshes per data frame.
    pub hold: u32,
    pub stop_after: Option<f64>,
    /// Nominal refresh rate of the display, for late-frame detection.
    pub refresh_hz: f64,
}

fn pack_size(w: u32, h: u32) -> u64 {
    ((w as u64) << 32) | h as u64
}

fn unpack_size(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

/// Handle the main thread keeps for a running presentation thread.
pub struct Presenter {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    size: Arc<AtomicU64>,
    pub stats: Arc<LiveStats>,
    thread: Option<JoinHandle<EndReport>>,
}

/// Marks the thread as finished and wakes the main thread, also on panic.
struct DoneGuard<F: Fn()> {
    done: Arc<AtomicBool>,
    wake: F,
}

impl<F: Fn()> Drop for DoneGuard<F> {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        (self.wake)();
    }
}

impl Presenter {
    /// Start presenting on `surface` (created on the main thread from the
    /// transmission window). `wake` is called once when the thread ends.
    pub fn spawn(
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        surface_size: (u32, u32),
        params: PresentParams,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Presenter> {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let size = Arc::new(AtomicU64::new(pack_size(surface_size.0, surface_size.1)));
        let stats = Arc::new(LiveStats::default());
        let thread = {
            let (stop, done, size, stats) = (stop.clone(), done.clone(), size.clone(), stats.clone());
            std::thread::Builder::new().name("photon-present".into()).spawn(move || {
                let _guard = DoneGuard { done, wake };
                let started = Instant::now();
                let session = params.session.clone();
                // Everything GPU-related is moved in and dropped inside the
                // loop function, i.e. before the guard reports completion.
                let outcome = present_loop(instance, surface, &size, &stop, &stats, params);
                let data_frames = stats.data_frames.load(Ordering::Relaxed);
                EndReport {
                    outcome,
                    data_frames,
                    refreshes: stats.refreshes.load(Ordering::Relaxed),
                    late: stats.late.load(Ordering::Relaxed),
                    elapsed: started.elapsed(),
                    stream_fraction: session.stream_fraction(data_frames),
                    surface: stats.surface_facts(),
                }
            })?
        };
        Ok(Presenter { stop, done, size, stats, thread: Some(thread) })
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// The window was resized (physical pixels); the swapchain follows.
    pub fn set_surface_size(&self, w: u32, h: u32) {
        self.size.store(pack_size(w, h), Ordering::Release);
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// Stop the thread and collect its report. The swapchain is destroyed on
    /// the presentation thread before this returns, so the window may be
    /// closed afterwards.
    pub fn join(mut self) -> EndReport {
        self.request_stop();
        match self.thread.take().map(JoinHandle::join) {
            Some(Ok(report)) => report,
            _ => EndReport::failed("The presentation thread stopped unexpectedly (graphics error).".into()),
        }
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn present_loop(
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    size: &AtomicU64,
    stop: &AtomicBool,
    stats: &LiveStats,
    params: PresentParams,
) -> Result<StopReason, String> {
    let PresentParams { session, hold, stop_after, refresh_hz } = params;
    let hold = hold.max(1);
    let info = session.info();
    let frame_size = (info.width, info.height);
    let stride = info.width as usize * 4;

    let (adapter, device, queue) = gpu::request_device(&instance, Some(&surface))?;
    let caps = surface.get_capabilities(&adapter);
    let (format, exact_format) = gpu::pick_surface_format(&caps.formats)
        .ok_or_else(|| format!("the display surface offers no 8-bit RGB format (available: {:?})", caps.formats))?;
    let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) { wgpu::CompositeAlphaMode::Opaque } else { wgpu::CompositeAlphaMode::Auto };

    let mut configured = unpack_size(size.load(Ordering::Acquire));
    if configured.0 == 0 || configured.1 == 0 {
        return Err("the transmission window has no size".into());
    }
    let mut config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        // For 8-bit formats `Auto` is plain SDR sRGB signalling: the bytes
        // are taken as already display-encoded, no conversion is requested.
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: configured.0,
        height: configured.1,
        // vsync; every submitted image is shown for at least one refresh
        present_mode: wgpu::PresentMode::Fifo,
        // two queued images: enough slack that a short hiccup on this
        // thread does not become a repeated refresh
        desired_maximum_frame_latency: 2,
        alpha_mode,
        view_formats: vec![],
    };
    surface.configure(&device, &config);

    let mut blitter = Blitter::new(&device, format, frame_size);
    let publish = |blitter: &Blitter, surface_size: (u32, u32), origin: (i32, i32)| {
        let facts = SurfaceFacts {
            adapter: gpu::adapter_label(&adapter),
            format: format!("{format:?}"),
            exact_format,
            surface_size,
            frame_size,
            origin,
            fits: blitter.fits(),
        };
        *stats.surface.lock().unwrap_or_else(|e| e.into_inner()) = Some(facts);
    };
    let origin = blitter.set_target_size(&queue, configured);
    publish(&blitter, configured, origin);

    // The only per-frame buffers; reused for the whole transmission.
    let mut pixels = vec![0u8; stride * info.height as usize];
    let mut scratch = session.scratch();
    // `pixels` always holds data frame `next_seq`, rendered ahead of time.
    let mut next_seq: u32 = 0;
    session.render(next_seq, &mut scratch, &mut pixels, stride);

    let _awake = KeepAwake::new();
    keepawake::boost_current_thread();

    let period = Duration::from_secs_f64(1.0 / refresh_hz.clamp(10.0, 1000.0));
    let late_after = period.mul_f64(LATE_FACTOR);
    let mut hold_pos: u32 = 0; // refreshes the current data frame has had
    let mut shown: u64 = 0; // data frames shown
    let mut refreshes: u64 = 0;
    let mut late: u64 = 0;
    let mut last_acquired: Option<Instant> = None;
    let mut window_start = Instant::now();
    let mut window_count: u32 = 0;

    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(StopReason::Operator);
        }
        let wanted = unpack_size(size.load(Ordering::Acquire));
        if wanted != configured && wanted.0 > 0 && wanted.1 > 0 {
            configured = wanted;
            config.width = wanted.0;
            config.height = wanted.1;
            surface.configure(&device, &config);
            let origin = blitter.set_target_size(&queue, configured);
            publish(&blitter, configured, origin);
        }

        // Blocks until the display has taken a previously presented image.
        let target = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                // not visible right now: nothing is shown, so nothing is counted
                last_acquired = None;
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                last_acquired = None;
                surface.configure(&device, &config);
                continue;
            }
            wgpu::CurrentSurfaceTexture::Validation => return Err("the display surface rejected the frame (validation error)".into()),
        };
        let acquired = Instant::now();

        let new_data_frame = hold_pos == 0;
        if new_data_frame {
            blitter.upload(&queue, &pixels);
        }
        let view = target.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("photon present") });
        blitter.draw(&mut encoder, &view);
        queue.submit([encoder.finish()]);
        queue.present(target);

        refreshes += 1;
        if let Some(previous) = last_acquired {
            if refreshes > WARMUP_REFRESHES && acquired.duration_since(previous) > late_after {
                late += 1;
                stats.late.store(late, Ordering::Relaxed);
            }
        }
        last_acquired = Some(acquired);
        stats.refreshes.store(refreshes, Ordering::Relaxed);

        window_count += 1;
        let window = acquired.duration_since(window_start);
        if window >= Duration::from_millis(500) {
            let mhz = window_count as f64 / window.as_secs_f64() * 1000.0;
            stats.present_mhz.store(mhz.round() as u32, Ordering::Relaxed);
            window_start = acquired;
            window_count = 0;
        }

        if new_data_frame {
            shown += 1;
            stats.data_frames.store(shown, Ordering::Relaxed);
            stats.presenting.store(true, Ordering::Relaxed);
            // The upload above copied `pixels` into the GPU queue, so the
            // buffer is free again: render the next data frame now.
            next_seq = next_seq.wrapping_add(1);
            session.render(next_seq, &mut scratch, &mut pixels, stride);
        }

        hold_pos += 1;
        if hold_pos >= hold {
            hold_pos = 0;
            if let Some(limit) = stop_after {
                if info.source_symbols > 0 && session.stream_fraction(shown) >= limit {
                    return Ok(StopReason::LimitReached);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_packing_round_trips() {
        for size in [(1920, 1080), (0, 0), (u32::MAX, 1), (3840, 2160)] {
            assert_eq!(unpack_size(pack_size(size.0, size.1)), size);
        }
    }
}
