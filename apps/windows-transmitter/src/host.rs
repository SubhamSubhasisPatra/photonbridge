//! Main-thread glue between eframe (the control window) and the transmission
//! window.
//!
//! eframe normally owns the winit event loop. Here it is created with
//! [`eframe::create_native`], which hands back an `ApplicationHandler`, and
//! [`Host`] wraps that handler: every event goes to eframe except those for
//! the transmission window, which is a plain winit window managed here.
//!
//! Doing it this way (instead of an egui viewport) gives three things egui
//! does not expose: the list of monitors with their pixel size, refresh rate
//! and scale factor; borderless fullscreen on one *specific* monitor; and a
//! swapchain that is entirely ours, so that frames reach it byte for byte
//! (see `gpu.rs`) and are paced by their own thread (see `present.rs`).

use crate::gpu;
use crate::link::{Command, DisplayInfo, EndReport, Link, RunState, StartRequest};
use crate::present::{PresentParams, Presenter};
use eframe::{EframeWinitApplication, UserEvent};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, StartCause, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowId};

/// Input on the transmission window is ignored for this long after it opens,
/// so that the click that started the transmission cannot also stop it.
const INPUT_GRACE: Duration = Duration::from_millis(400);

/// How often the display list is refreshed while idle.
const RESCAN_INTERVAL: Duration = Duration::from_secs(2);

/// Wakes the UI from other threads; filled in once eframe has created its
/// egui context.
pub type Waker = Arc<OnceLock<eframe::egui::Context>>;

fn wake(waker: &Waker) {
    if let Some(ctx) = waker.get() {
        ctx.request_repaint();
    }
}

struct Active {
    id: WindowId,
    opened: Instant,
    // Field order matters: the presenter (which owns the swapchain) is
    // dropped before the window.
    presenter: Presenter,
    window: Arc<Window>,
}

pub struct Host<'a> {
    eframe: EframeWinitApplication<'a>,
    link: Link,
    waker: Waker,
    monitors: Vec<MonitorHandle>,
    last_scan: Option<Instant>,
    active: Option<Active>,
    /// The transmission window that was closed last; trailing events for it
    /// (e.g. `Destroyed`) are dropped instead of being handed to eframe.
    closed: Option<WindowId>,
}

impl<'a> Host<'a> {
    pub fn new(eframe: EframeWinitApplication<'a>, link: Link, waker: Waker) -> Host<'a> {
        Host { eframe, link, waker, monitors: Vec::new(), last_scan: None, active: None, closed: None }
    }

    fn scan_displays(&mut self, event_loop: &ActiveEventLoop) {
        let primary = event_loop.primary_monitor();
        let monitors: Vec<MonitorHandle> = event_loop.available_monitors().collect();
        let displays: Vec<DisplayInfo> = monitors
            .iter()
            .map(|m| {
                let (size, pos) = (m.size(), m.position());
                // Windows reports device paths such as `\\.\DISPLAY1`.
                let name = m.name().unwrap_or_default().trim_start_matches(r"\\.\").to_string();
                DisplayInfo {
                    name,
                    width: size.width,
                    height: size.height,
                    x: pos.x,
                    y: pos.y,
                    refresh_mhz: m.refresh_rate_millihertz().filter(|&r| r > 0),
                    scale_factor: m.scale_factor(),
                    primary: primary.as_ref() == Some(m),
                }
            })
            .collect();
        self.monitors = monitors;
        self.last_scan = Some(Instant::now());
        let mut state = self.link.lock();
        if state.displays != displays || state.displays_rev == 0 {
            state.displays = displays;
            state.displays_rev += 1;
            drop(state);
            wake(&self.waker);
        }
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, request: &StartRequest) -> Result<Active, String> {
        if request.displays_rev != self.link.lock().displays_rev {
            return Err("The display configuration changed. Check the display selection and prepare again.".into());
        }
        let monitor = self.monitors.get(request.display).cloned().ok_or("The selected display is no longer connected.")?;
        let refresh_hz = monitor.refresh_rate_millihertz().filter(|&r| r > 0).map_or(60.0, |m| m as f64 / 1000.0);

        // Borderless fullscreen on exactly this monitor. With a flip-model
        // swapchain this is what Windows promotes to direct scan-out; a true
        // exclusive mode switch would add nothing and could change the
        // refresh rate behind our back.
        #[allow(unused_mut)]
        let mut attributes = Window::default_attributes()
            .with_title("PhotonBridge \u{2013} transmitting (Esc to stop)")
            .with_decorations(false)
            .with_resizable(false)
            .with_position(monitor.position())
            .with_inner_size(monitor.size())
            .with_fullscreen(Some(Fullscreen::Borderless(Some(monitor.clone()))))
            .with_active(true);
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows as _;
            // no drop target (keeps OLE out of this window), no shadow frame
            attributes = attributes.with_drag_and_drop(false).with_undecorated_shadow(false);
        }
        let window = Arc::new(event_loop.create_window(attributes).map_err(|e| format!("Could not open the transmission window: {e}"))?);
        window.set_cursor_visible(false);
        window.focus_window();

        let instance = gpu::new_instance();
        let surface = instance.create_surface(window.clone()).map_err(|e| format!("Could not create the display surface: {e}"))?;
        let mut size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            size = monitor.size();
        }
        let params = PresentParams { session: request.session.clone(), hold: request.hold, stop_after: request.stop_after, refresh_hz };
        let waker = self.waker.clone();
        let presenter = Presenter::spawn(instance, surface, (size.width, size.height), params, move || wake(&waker))
            .map_err(|e| format!("Could not start the presentation thread: {e}"))?;
        Ok(Active { id: window.id(), opened: Instant::now(), presenter, window })
    }

    fn start(&mut self, event_loop: &ActiveEventLoop, request: StartRequest) {
        if self.active.is_some() {
            return;
        }
        match self.open(event_loop, &request) {
            Ok(active) => {
                let mut state = self.link.lock();
                state.last = None;
                state.run = RunState::Running { stats: active.presenter.stats.clone(), hold: request.hold, session: request.session };
                drop(state);
                self.active = Some(active);
            }
            Err(message) => {
                let mut state = self.link.lock();
                state.run = RunState::Idle;
                state.last = Some(EndReport::failed(message));
            }
        }
        wake(&self.waker);
    }

    /// Close the transmission window and publish the report.
    fn finish(&mut self) {
        let Some(Active { id, presenter, window, .. }) = self.active.take() else { return };
        self.closed = Some(id);
        let report = presenter.join();
        window.set_cursor_visible(true);
        drop(window);
        let mut state = self.link.lock();
        state.run = RunState::Idle;
        state.last = Some(report);
        drop(state);
        wake(&self.waker);
    }

    fn transmission_event(&mut self, event: WindowEvent) {
        let Some(active) = &self.active else { return };
        let armed = active.opened.elapsed() >= INPUT_GRACE;
        match event {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed && event.logical_key == Key::Named(NamedKey::Escape) => {
                active.presenter.request_stop();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } if armed => active.presenter.request_stop(),
            WindowEvent::Touch(_) if armed => active.presenter.request_stop(),
            WindowEvent::CloseRequested | WindowEvent::Destroyed => active.presenter.request_stop(),
            WindowEvent::Resized(size) => active.presenter.set_surface_size(size.width, size.height),
            // Some platforms show the pointer again when the window regains focus.
            WindowEvent::Focused(true) | WindowEvent::CursorEntered { .. } => active.window.set_cursor_visible(false),
            _ => {}
        }
    }

    /// Runs at the end of every event-loop iteration, after eframe.
    fn pump(&mut self, event_loop: &ActiveEventLoop) {
        let commands = std::mem::take(&mut self.link.lock().commands);
        for command in commands {
            match command {
                Command::Start(request) => self.start(event_loop, request),
                Command::Stop => {
                    if let Some(active) = &self.active {
                        active.presenter.request_stop();
                    }
                }
                Command::RescanDisplays => self.scan_displays(event_loop),
            }
        }
        if self.active.as_ref().is_some_and(|a| a.presenter.is_done()) {
            self.finish();
        }
        if self.active.is_none() && self.last_scan.is_none_or(|t| t.elapsed() >= RESCAN_INTERVAL) {
            self.scan_displays(event_loop);
        }
    }
}

impl ApplicationHandler<UserEvent> for Host<'_> {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.eframe.new_events(event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.resumed(event_loop);
        self.scan_displays(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.eframe.user_event(event_loop, event);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        if self.active.as_ref().is_some_and(|a| a.id == window_id) {
            self.transmission_event(event);
        } else if self.closed == Some(window_id) {
            // late event for a transmission window that is already gone
        } else {
            self.eframe.window_event(event_loop, window_id, event);
        }
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, device_id: DeviceId, event: DeviceEvent) {
        self.eframe.device_event(event_loop, device_id, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.about_to_wait(event_loop);
        self.pump(event_loop);
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.suspended(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        // The control window is gone: stop transmitting before tearing down.
        self.finish();
        self.eframe.exiting(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.memory_warning(event_loop);
    }
}
