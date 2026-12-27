//! State shared between the control UI, the window host (main thread) and the
//! presentation thread.
//!
//! The UI never touches winit or wgpu. It reads the display list and the live
//! counters from here and posts [`Command`]s; the host picks them up at the
//! end of the same event-loop iteration.

use photon_renderer::TxSession;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// A connected display, as reported by the window system.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub name: String,
    /// Size in physical pixels (what the frame is sized for).
    pub width: u32,
    pub height: u32,
    /// Position of the top-left corner on the virtual desktop.
    pub x: i32,
    pub y: i32,
    /// Refresh rate in millihertz, if the system reports one.
    pub refresh_mhz: Option<u32>,
    pub scale_factor: f64,
    pub primary: bool,
}

impl DisplayInfo {
    /// Refresh rate to plan with; 60 Hz if the system does not say.
    pub fn refresh_hz(&self) -> f64 {
        self.refresh_mhz.map_or(60.0, |m| m as f64 / 1000.0)
    }

    /// Within half a hertz of 60 (59.94 Hz panels count).
    pub fn is_60hz(&self) -> bool {
        self.refresh_mhz.is_some_and(|m| (59_400..=60_600).contains(&m))
    }

    /// Compact name for a picker, e.g. `"1: DISPLAY1 (primary)"`.
    pub fn short_label(&self, index: usize) -> String {
        let name = if self.name.is_empty() { "Display".to_string() } else { self.name.clone() };
        format!("{}: {name}{}", index + 1, if self.primary { " (primary)" } else { "" })
    }

    /// `"1920x1080 px, 60 Hz, 150 % scaling"` (with proper separators).
    pub fn details(&self) -> String {
        let refresh = self.refresh_mhz.map_or("refresh rate unknown".to_string(), crate::util::hz);
        format!("{}\u{00d7}{} px \u{00b7} {refresh} \u{00b7} {:.0} % scaling", self.width, self.height, self.scale_factor * 100.0)
    }

    pub fn label(&self, index: usize) -> String {
        let refresh = self.refresh_mhz.map_or("? Hz".to_string(), crate::util::hz);
        let name = if self.name.is_empty() { String::new() } else { format!(" {}", self.name) };
        format!(
            "{}:{name} \u{2013} {}\u{00d7}{} @ {refresh}, {:.0} %{}",
            index + 1,
            self.width,
            self.height,
            self.scale_factor * 100.0,
            if self.primary { ", primary" } else { "" }
        )
    }
}

pub struct StartRequest {
    pub session: Arc<TxSession>,
    /// Index into the display list of revision `displays_rev`.
    pub display: usize,
    pub displays_rev: u64,
    /// Refreshes per data frame (1..=4).
    pub hold: u32,
    /// Stop once this multiple of the source data has been shown.
    pub stop_after: Option<f64>,
}

pub enum Command {
    Start(StartRequest),
    Stop,
    RescanDisplays,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// Stop button, Esc, mouse click or window close.
    Operator,
    /// The configured multiple of the source data was reached.
    LimitReached,
}

/// Counters the presentation thread updates while it runs.
#[derive(Default)]
pub struct LiveStats {
    /// Data frames shown so far (the frame currently on screen included).
    pub data_frames: AtomicU64,
    /// Display refreshes presented.
    pub refreshes: AtomicU64,
    /// Refreshes that arrived more than 1.5 refresh periods after the previous one.
    pub late: AtomicU64,
    /// Presentation rate over the last ~half second, in millihertz.
    pub present_mhz: AtomicU32,
    /// Set once the first frame is on screen.
    pub presenting: AtomicBool,
    /// Facts fixed at start-up: adapter, surface format, placement.
    pub surface: Mutex<Option<SurfaceFacts>>,
}

impl LiveStats {
    pub fn surface_facts(&self) -> Option<SurfaceFacts> {
        self.surface.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceFacts {
    pub adapter: String,
    pub format: String,
    /// `false` if only an sRGB swapchain was available.
    pub exact_format: bool,
    pub surface_size: (u32, u32),
    pub frame_size: (u32, u32),
    pub origin: (i32, i32),
    /// `false` if the frame is larger than the surface and had to be cropped.
    pub fits: bool,
}

/// What happened in the transmission that just ended.
#[derive(Debug, Clone)]
pub struct EndReport {
    pub outcome: Result<StopReason, String>,
    pub data_frames: u64,
    pub refreshes: u64,
    pub late: u64,
    pub elapsed: Duration,
    /// Multiple of the source data that was shown (0 for a test pattern).
    pub stream_fraction: f64,
    pub surface: Option<SurfaceFacts>,
}

impl EndReport {
    pub fn failed(message: String) -> EndReport {
        EndReport { outcome: Err(message), data_frames: 0, refreshes: 0, late: 0, elapsed: Duration::ZERO, stream_fraction: 0.0, surface: None }
    }

    pub fn average_present_hz(&self) -> f64 {
        let secs = self.elapsed.as_secs_f64();
        if secs > 0.0 { self.refreshes as f64 / secs } else { 0.0 }
    }
}

pub enum RunState {
    Idle,
    Running { stats: Arc<LiveStats>, hold: u32, session: Arc<TxSession> },
}

pub struct LinkState {
    pub displays: Vec<DisplayInfo>,
    /// Bumped whenever `displays` changes.
    pub displays_rev: u64,
    pub commands: Vec<Command>,
    pub run: RunState,
    /// Report of the most recent transmission, until the next one starts.
    pub last: Option<EndReport>,
}

/// Cloneable handle to the shared state.
#[derive(Clone)]
pub struct Link(Arc<Mutex<LinkState>>);

impl Default for Link {
    fn default() -> Self {
        Link(Arc::new(Mutex::new(LinkState { displays: Vec::new(), displays_rev: 0, commands: Vec::new(), run: RunState::Idle, last: None })))
    }
}

impl Link {
    pub fn lock(&self) -> MutexGuard<'_, LinkState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn post(&self, command: Command) {
        self.lock().commands.push(command);
    }

    pub fn is_running(&self) -> bool {
        matches!(self.lock().run, RunState::Running { .. })
    }
}

/// Stream position as the operator should read it: progress through the first
/// pass, then a multiple of the source data. Deliberately not a completion
/// percentage: the link is one-way and the receiver's state is unknown here.
pub fn stream_position(session: &TxSession, data_frames: u64) -> String {
    if session.info().source_symbols == 0 {
        return "test pattern (no file data)".into();
    }
    let fraction = session.stream_fraction(data_frames);
    if fraction < 1.0 {
        format!("pass 1: {:.0} %", (fraction * 100.0).floor())
    } else {
        format!("{fraction:.1}\u{00d7} (repair symbols)")
    }
}

/// Load an `f64`-free snapshot of the counters.
pub fn snapshot(stats: &LiveStats) -> (u64, u64, u64, f64) {
    (
        stats.data_frames.load(Ordering::Relaxed),
        stats.refreshes.load(Ordering::Relaxed),
        stats.late.load(Ordering::Relaxed),
        stats.present_mhz.load(Ordering::Relaxed) as f64 / 1000.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use photon_renderer::TxOptions;

    #[test]
    fn stream_position_never_claims_completion() {
        // incompressible, so that the object spans many frames
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let data: Vec<u8> = (0..400_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect();
        let tx = TxSession::from_memory(&[("a.bin", &data)], &TxOptions { session_id: Some(7), ..Default::default() }).unwrap();
        let pass = tx.info().frames_per_pass;
        assert!(pass > 2);
        assert!(stream_position(&tx, 1).starts_with("pass 1: "));
        assert!(stream_position(&tx, pass - 1).starts_with("pass 1: "));
        let later = stream_position(&tx, pass * 2);
        assert!(later.contains("repair symbols") && later.starts_with('2'), "{later}");
        assert!(!later.contains('%'), "{later}");
        let pattern = TxSession::test_pattern(&TxOptions::default()).unwrap();
        assert!(stream_position(&pattern, 100).contains("test pattern"));
    }

    #[test]
    fn sixty_hertz_detection() {
        let mut d = DisplayInfo { name: "X".into(), width: 1920, height: 1080, x: 0, y: 0, refresh_mhz: Some(59_940), scale_factor: 1.5, primary: true };
        assert!(d.is_60hz());
        assert_eq!(d.label(0), "1: X \u{2013} 1920\u{00d7}1080 @ 59.94 Hz, 150 %, primary");
        d.refresh_mhz = Some(120_000);
        assert!(!d.is_60hz());
        d.refresh_mhz = None;
        assert!(!d.is_60hz());
        assert_eq!(d.refresh_hz(), 60.0);
    }
}
