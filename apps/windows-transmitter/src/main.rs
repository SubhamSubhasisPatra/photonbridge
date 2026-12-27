//! PhotonBridge desktop transmitter.
//!
//! Shows files as a stream of coded frames on a display; an iPhone camera
//! decodes them. Windows 11 is the product; the same code builds on macOS so
//! that it can be compiled and smoke-tested there.
//!
//! ```text
//! main.rs      command line, start-up
//! ui.rs        control window (egui)
//! host.rs      event-loop glue: eframe + the transmission window (winit)
//! present.rs   presentation thread: vsync pacing, counters
//! gpu.rs       byte-exact 1:1 blit (wgpu) and its offscreen self-test
//! session.rs   settings -> photon-renderer session; text summary
//! link.rs      state shared between the three threads of control
//! keepawake.rs display sleep, thread priority, console (platform bits)
//! util.rs      formatting, FNV-1a
//! ```
//!
//! All encoding lives in the `photon-*` core crates, shared with the macOS
//! transmitter; this crate only decides what to send and puts the rendered
//! pixels on the glass unmodified.

// Release builds on Windows are GUI-subsystem programs (no console window).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod gpu;
mod host;
mod keepawake;
mod link;
mod present;
mod session;
mod ui;
mod util;

use eframe::egui;
use photon_codec::Profile;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

const APP_NAME: &str = "PhotonBridge Transmitter";

/// Session id used by `--selftest` unless `--session` overrides it.
const SELFTEST_SESSION: u32 = 0x5042_5354;
/// Session id of the platform-independent reference frames.
const REFERENCE_SESSION: u32 = 0x5042_0001;

const USAGE: &str = "\
PhotonBridge Transmitter

USAGE
  photonbridge-transmitter [PATH...]
      Open the control window, optionally with files/folders preselected.

  photonbridge-transmitter --selftest PATH [--profile NAME] [--display WxH] [--session HEX]
      No window. Prepare PATH, render three frames, print the session summary
      and FNV-1a 64-bit checksums of the RGBA pixels, exit 0.
      Defaults: profile sturdy, display 1920x1080.

  photonbridge-transmitter --gpu-selftest
      No window. Render frames through the presentation pipeline into an
      offscreen target and verify that every byte arrives unchanged.

  photonbridge-transmitter --help | --version
";

enum Mode {
    Gui { paths: Vec<PathBuf>, snapshot: Option<PathBuf> },
    Selftest { path: PathBuf, profile: Profile, display: (u32, u32), session: u32 },
    GpuSelftest,
    Help,
    Version,
}

fn parse_display(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

fn parse_args(args: &[String]) -> Result<Mode, String> {
    let mut paths = Vec::new();
    let mut selftest: Option<PathBuf> = None;
    let mut snapshot: Option<PathBuf> = None;
    let mut gpu = false;
    let mut profile = Profile::by_name(session::DEFAULT_PROFILE).unwrap_or(Profile::BALANCED);
    let mut display = (1920, 1080);
    let mut session_id = SELFTEST_SESSION;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" | "/?" => return Ok(Mode::Help),
            "-V" | "--version" => return Ok(Mode::Version),
            "--selftest" => selftest = Some(PathBuf::from(value("--selftest")?)),
            "--gpu-selftest" => gpu = true,
            // developer aid: save a picture of the control window and quit
            "--ui-snapshot" => snapshot = Some(PathBuf::from(value("--ui-snapshot")?)),
            "--profile" => {
                let name = value("--profile")?;
                profile = Profile::by_name(&name).ok_or_else(|| {
                    format!("unknown profile {name:?}; choose one of: {}", Profile::ALL.map(|p| p.name).join(", "))
                })?;
            }
            "--display" => {
                let text = value("--display")?;
                display = parse_display(&text).ok_or_else(|| format!("--display expects WIDTHxHEIGHT, got {text:?}"))?;
            }
            "--session" => {
                let text = value("--session")?;
                session_id = u32::from_str_radix(text.trim_start_matches("0x"), 16).ok().filter(|&id| id != 0).ok_or_else(|| format!("--session expects a non-zero 32-bit hex number, got {text:?}"))?;
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            path => paths.push(PathBuf::from(path)),
        }
    }
    if gpu {
        return Ok(Mode::GpuSelftest);
    }
    if let Some(path) = selftest {
        return Ok(Mode::Selftest { path, profile, display, session: session_id });
    }
    Ok(Mode::Gui { paths, snapshot })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match parse_args(&args) {
        Ok(mode) => mode,
        Err(message) => {
            keepawake::attach_parent_console();
            eprintln!("error: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match mode {
        Mode::Help => {
            keepawake::attach_parent_console();
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Mode::Version => {
            keepawake::attach_parent_console();
            println!("photonbridge-transmitter {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Mode::Selftest { path, profile, display, session } => {
            keepawake::attach_parent_console();
            match selftest(&path, profile, display, session) {
                Ok(report) => {
                    print!("{report}");
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("selftest failed: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        Mode::GpuSelftest => {
            keepawake::attach_parent_console();
            match gpu::selftest() {
                Ok((report, ok)) => {
                    print!("{report}");
                    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
                }
                Err(message) => {
                    eprintln!("gpu selftest failed: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        Mode::Gui { paths, snapshot } => match run_gui(paths, snapshot) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("error: {message}");
                // release builds have no console: say it in a dialog as well
                rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title(APP_NAME).set_description(message).show();
                ExitCode::FAILURE
            }
        },
    }
}

/// `--selftest`: everything up to, but not including, the GPU.
fn selftest(path: &std::path::Path, profile: Profile, display: (u32, u32), session_id: u32) -> Result<String, String> {
    use session::{PrepRequest, SourceKind};
    use std::fmt::Write as _;

    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    let request = PrepRequest { source: SourceKind::Files, paths: vec![path.to_path_buf()], profile, parity: None, display, session_id: Some(session_id) };
    let tx = request.build()?;
    let info = tx.info();

    let mut out = String::new();
    let _ = writeln!(out, "PhotonBridge transmitter selftest ({} {}, v{})", std::env::consts::OS, std::env::consts::ARCH, env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "path              : {}", path.display());
    let _ = writeln!(out, "display           : {}x{}", display.0, display.1);
    out.push_str(&session::describe(info, 60.0));

    // Render through the same call the presentation thread uses.
    let stride = info.width as usize * 4;
    let mut pixels = vec![0u8; session::frame_len(info)];
    let mut scratch = tx.scratch();
    let mut sums = [0u64; 3];
    let mut render_ms = [0f64; 3];
    for seq in 0..sums.len() {
        let started = std::time::Instant::now();
        tx.render(seq as u32, &mut scratch, &mut pixels, stride);
        render_ms[seq] = started.elapsed().as_secs_f64() * 1000.0;
        sums[seq] = util::fnv1a64(&pixels);
    }
    let _ = writeln!(
        out,
        "rendered          : {} frames, {}x{} RGBA, {:.2} / {:.2} / {:.2} ms (the first includes thread-pool start-up)",
        sums.len(),
        info.width,
        info.height,
        render_ms[0],
        render_ms[1],
        render_ms[2]
    );
    for (seq, sum) in sums.iter().enumerate() {
        let _ = writeln!(out, "frame {seq} fnv1a64   : {sum:016x}");
    }
    if sums[0] == sums[1] || sums[1] == sums[2] {
        return Err("consecutive frames are identical".into());
    }
    // rendering again must give the same pixels
    tx.render(0, &mut scratch, &mut pixels, stride);
    if util::fnv1a64(&pixels) != sums[0] {
        return Err("frame 0 is not reproducible".into());
    }

    // The archive records its creation time and the files' metadata, so the
    // checksums above are only comparable between runs that agree on those.
    // The test-pattern frames below depend on nothing but the code.
    let _ = writeln!(out, "reference frames  : test pattern, session {REFERENCE_SESSION:08x}, frame 0, 1920x1080 (platform independent)");
    for p in Profile::ALL {
        let reference = PrepRequest { source: SourceKind::TestPattern, paths: Vec::new(), profile: p, parity: None, display: (1920, 1080), session_id: Some(REFERENCE_SESSION) }.build()?;
        let _ = writeln!(out, "  {:<9} fnv1a64 : {:016x}", p.name, util::fnv1a64(&session::render_frame(&reference, 0)));
    }
    let _ = writeln!(out, "selftest          : ok");
    Ok(out)
}

fn run_gui(paths: Vec<PathBuf>, snapshot: Option<PathBuf>) -> Result<(), String> {
    use winit::event_loop::EventLoop;

    let event_loop = EventLoop::<eframe::UserEvent>::with_user_event().build().map_err(|e| format!("could not start the window system: {e}"))?;
    let link = link::Link::default();
    let waker: host::Waker = Arc::new(OnceLock::new());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size(ui::WINDOW_SIZE)
            .with_min_inner_size(ui::WINDOW_SIZE)
            .with_resizable(false)
            .with_maximize_button(false)
            .with_drag_and_drop(true),
        centered: true,
        renderer: eframe::Renderer::Wgpu,
        persist_window: false,
        ..Default::default()
    };
    let (app_link, app_waker) = (link.clone(), waker.clone());
    let app = eframe::create_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            let _ = app_waker.set(cc.egui_ctx.clone());
            let mut control = ui::ControlApp::new(&cc.egui_ctx, app_link);
            control.add_paths(&cc.egui_ctx, paths.iter().cloned());
            Ok(match snapshot {
                Some(out) => Box::new(SnapshotApp::new(control, out, !paths.is_empty())) as Box<dyn eframe::App>,
                None => Box::new(control),
            })
        }),
        &event_loop,
    );
    let mut host = host::Host::new(app, link, waker);
    event_loop.run_app(&mut host).map_err(|e| format!("the window system stopped with an error: {e}"))
}

/// `--ui-snapshot`: show the control window, optionally prepare the given
/// paths, save one screenshot as a BMP file and quit. Never starts a
/// transmission.
struct SnapshotApp {
    control: ui::ControlApp,
    out: PathBuf,
    prepare: bool,
    frames: u32,
    requested: bool,
    saved: Arc<AtomicBool>,
}

impl SnapshotApp {
    fn new(control: ui::ControlApp, out: PathBuf, prepare: bool) -> SnapshotApp {
        SnapshotApp { control, out, prepare, frames: 0, requested: false, saved: Arc::new(AtomicBool::new(false)) }
    }
}

impl eframe::App for SnapshotApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.control.draw(ui, Some(frame));
        self.frames += 1;
        if self.prepare && self.frames == 5 {
            self.control.prepare(&ctx);
        }
        let settled = self.frames > 20 && !self.control.is_preparing() && (!self.prepare || self.control.is_ready());
        if settled && !self.requested {
            self.requested = true;
            let (out, saved, wake) = (self.out.clone(), self.saved.clone(), ctx.clone());
            ctx.request_screenshot(move |image| {
                if let Err(e) = write_bmp(&out, &image) {
                    eprintln!("could not write {}: {e}", out.display());
                }
                saved.store(true, Ordering::Release);
                wake.request_repaint();
            });
        }
        if self.saved.load(Ordering::Acquire) || self.frames > 3000 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

/// Minimal 24-bit BMP writer (bottom-up rows, padded to four bytes).
fn write_bmp(path: &std::path::Path, image: &egui::ColorImage) -> std::io::Result<()> {
    let [w, h] = image.resolution();
    let row = (w * 3).div_ceil(4) * 4;
    let mut data = Vec::with_capacity(54 + row * h);
    data.extend_from_slice(b"BM");
    data.extend_from_slice(&((54 + row * h) as u32).to_le_bytes());
    data.extend_from_slice(&[0; 4]);
    data.extend_from_slice(&54u32.to_le_bytes());
    data.extend_from_slice(&40u32.to_le_bytes());
    data.extend_from_slice(&(w as i32).to_le_bytes());
    data.extend_from_slice(&(h as i32).to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&24u16.to_le_bytes());
    data.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        for x in 0..w {
            let c = image.pixels()[y * w + x];
            data.extend_from_slice(&[c.b(), c.g(), c.r()]);
        }
        data.resize(data.len() + (row - w * 3), 0);
    }
    std::fs::write(path, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn command_line_modes() {
        assert!(matches!(parse_args(&args(&[])), Ok(Mode::Gui { paths, snapshot: None }) if paths.is_empty()));
        assert!(matches!(parse_args(&args(&["a.txt", "dir"])), Ok(Mode::Gui { paths, .. }) if paths.len() == 2));
        assert!(matches!(parse_args(&args(&["--gpu-selftest"])), Ok(Mode::GpuSelftest)));
        assert!(matches!(parse_args(&args(&["--help"])), Ok(Mode::Help)));
        match parse_args(&args(&["--selftest", "x.bin", "--profile", "dense", "--display", "2560x1440", "--session", "0xabc"])) {
            Ok(Mode::Selftest { path, profile, display, session }) => {
                assert_eq!((path, profile.name, display, session), (PathBuf::from("x.bin"), "dense", (2560, 1440), 0xabc));
            }
            _ => panic!("expected selftest mode"),
        }
        assert!(matches!(parse_args(&args(&["--selftest", "x"])), Ok(Mode::Selftest { profile, display: (1920, 1080), session: SELFTEST_SESSION, .. }) if profile.name == session::DEFAULT_PROFILE));
        for bad in [&["--selftest"][..], &["--profile", "nope"], &["--display", "big"], &["--session", "0"], &["--frobnicate"]] {
            assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn selftest_reports_checksums_for_a_real_file() {
        let dir = std::env::temp_dir().join(format!("photon-selftest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.bin");
        std::fs::write(&file, vec![42u8; 70_000]).unwrap();
        let report = selftest(&file, Profile::BALANCED, (1920, 1080), SELFTEST_SESSION).unwrap();
        for needle in ["session id        : 50425354", "frame 0 fnv1a64", "frame 2 fnv1a64", "safe", "sturdy", "extreme", "selftest          : ok"] {
            assert!(report.contains(needle), "missing {needle:?} in\n{report}");
        }
        assert!(selftest(&dir.join("missing"), Profile::BALANCED, (1920, 1080), 1).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
