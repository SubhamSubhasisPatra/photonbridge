//! Command execution: the summary, the terminal fitting helper and the
//! transmit loop (pace -> render -> encode -> present).

use std::io::Write;
use std::time::{Duration, Instant};

use pb_frame::{ModuleFrame, Options, Session};
use pb_term::{place, HalfBlockRenderer, Pacer, Placement, TermSize, Terminal};

use crate::args::{self, Coding, Command, Display, Limit};
use crate::demo::Demo;
use crate::{dump, selftest, summary};

const FIT_HINT: &str = "shrink the font (macOS: Cmd and minus; Windows Terminal: Ctrl and minus) and maximise the window";

/// Anything that can paint numbered frames: a session, or the demo picture.
pub trait Source {
    fn new_frame(&self) -> ModuleFrame;
    fn render(&self, frame_seq: u32, out: &mut ModuleFrame);
    /// Passes over the source completed after `frames` frames.
    fn passes(&self, frames: u64) -> f64;
    /// Short label for the window title.
    fn label(&self) -> String;
}

impl Source for Session {
    fn new_frame(&self) -> ModuleFrame {
        Session::new_frame(self)
    }
    fn render(&self, frame_seq: u32, out: &mut ModuleFrame) {
        Session::render(self, frame_seq, out)
    }
    fn passes(&self, frames: u64) -> f64 {
        self.stream_fraction(frames)
    }
    fn label(&self) -> String {
        format!("session {:08x}", self.info().session_id)
    }
}

impl Source for Demo {
    fn new_frame(&self) -> ModuleFrame {
        Demo::new_frame(self)
    }
    fn render(&self, frame_seq: u32, out: &mut ModuleFrame) {
        Demo::render(self, frame_seq, out)
    }
    fn passes(&self, frames: u64) -> f64 {
        frames as f64 / 100.0
    }
    fn label(&self) -> String {
        "demo (not decodable)".into()
    }
}

pub fn options(coding: &Coding) -> Options {
    Options { rs_parity: coding.parity, session_id: coding.session, created_unix: coding.created, carousel: coding.carousel, color: coding.color }
}

pub fn execute(command: Command) -> Result<(), String> {
    match command {
        Command::Help => {
            print!("{}", args::USAGE);
            Ok(())
        }
        Command::Version => {
            println!("pbcli {}", args::VERSION);
            Ok(())
        }
        Command::Selftest => selftest::run(),
        Command::Info { paths, coding, fps } => {
            let session = Session::from_paths(&paths, &options(&coding)).map_err(|e| e.to_string())?;
            println!("PhotonBridge transmission");
            print!("{}", summary::format(session.info(), fps));
            Ok(())
        }
        Command::Dump { paths, test_pattern, coding, frame, out, scale } => {
            let opts = options(&coding);
            let session = if test_pattern { Session::test_pattern(&opts) } else { Session::from_paths(&paths, &opts) }.map_err(|e| e.to_string())?;
            let mut picture = session.new_frame();
            session.render(frame, &mut picture);
            let (bytes, grey) = dump::write_image(&picture, scale, &out)?;
            println!(
                "frame {frame} of session {:08x}: {} x {} modules at {scale} px -> {} ({}, {bytes} bytes)",
                session.info().session_id,
                picture.width,
                picture.height,
                out.display(),
                if grey { "PGM" } else { "PPM" }
            );
            Ok(())
        }
        Command::Send { paths, coding, display } => {
            require_terminal(&display)?;
            let session = Session::from_paths(&paths, &options(&coding)).map_err(|e| e.to_string())?;
            println!("PhotonBridge transmission");
            print!("{}", summary::format(session.info(), display.fps));
            transmit(&session, &display)
        }
        Command::TestPattern { coding, display } => {
            require_terminal(&display)?;
            let session = Session::test_pattern(&options(&coding)).map_err(|e| e.to_string())?;
            println!("PhotonBridge test pattern");
            print!("{}", summary::format(session.info(), display.fps));
            transmit(&session, &display)
        }
        Command::Demo { color, display } => {
            require_terminal(&display)?;
            println!("PhotonBridge display demo (a picture for checking the terminal; it carries no data)");
            transmit(&Demo { color }, &display)
        }
    }
}

fn current_size(display: &Display) -> Option<TermSize> {
    match display.assume_size {
        Some((cols, rows)) => Some(TermSize { cols, rows }),
        None => pb_term::size(),
    }
}

fn require_terminal(display: &Display) -> Result<(), String> {
    if current_size(display).is_none() {
        return Err("standard output is not a terminal, so there is nowhere to draw the frames. \
                    Run pbcli directly in a terminal window, or use `pbcli dump <files> --frame N --out frame.pgm` to write a frame as an image."
            .into());
    }
    Ok(())
}

/// Totals printed after the terminal has been restored.
#[derive(Debug, Default)]
struct Totals {
    frames: u64,
    late: u64,
    bytes: u64,
    seconds: f64,
    passes: f64,
}

fn transmit(source: &dyn Source, display: &Display) -> Result<(), String> {
    let mut frame = source.new_frame();
    let (width, height) = (frame.width, frame.height);
    let (need_cols, need_rows) = summary::required_terminal(width, height);

    wait_until_it_fits(display, width, height)?;
    if !display.yes {
        countdown();
    }

    let mut term = Terminal::enter().map_err(|e| format!("cannot take over the terminal: {e}"))?;
    let mut renderer = HalfBlockRenderer::new();
    renderer.set_exact_colors(display.exact_color);
    let mut totals = Totals::default();
    let mut failure: Option<String> = None;
    let label = source.label();
    let started = Instant::now();

    let mut size = current_size(display).unwrap_or(TermSize { cols: 0, rows: 0 });
    let mut placement: Option<Placement> = place(width, height, size);
    let mut pacer = Pacer::new(display.fps);
    let mut late_before = 0u64; // late frames of pacers already retired
    let mut last_size_check = Instant::now();
    let mut last_title: Option<Instant> = None;
    let mut need_clear = false;
    // Times of the first and the latest frame, for the measured rate.
    let mut frame_times: Option<(Instant, Instant)> = None;

    loop {
        if term.interrupted() {
            break;
        }
        let done = match display.limit {
            Limit::Forever => false,
            Limit::Seconds(s) => started.elapsed().as_secs_f64() >= s,
            Limit::Passes(p) => source.passes(totals.frames) >= p,
        };
        if done {
            break;
        }

        // Follow window resizes: re-centre, or pause while it does not fit.
        if placement.is_none() || last_size_check.elapsed() >= Duration::from_secs(1) {
            last_size_check = Instant::now();
            let now = current_size(display).unwrap_or(TermSize { cols: 0, rows: 0 });
            if now != size || placement.is_none() {
                let was_paused = placement.is_none();
                size = now;
                placement = place(width, height, size);
                need_clear = true;
                if placement.is_none() {
                    let text = format!("PAUSED: terminal is {} x {}, the picture needs {need_cols} x {need_rows} - {FIT_HINT}", size.cols, size.rows);
                    let mut message = b"\x1b[0;97;40m\x1b[2J\x1b[1;1H".to_vec();
                    message.extend(text.chars().take(size.cols.max(1) as usize).collect::<String>().bytes());
                    if let Err(e) = term.present(&message) {
                        failure = Some(format!("writing to the terminal failed: {e}"));
                        break;
                    }
                    term.set_title(&format!("PhotonBridge PAUSED - terminal too small ({} x {}, need {need_cols} x {need_rows})", size.cols, size.rows));
                } else if was_paused {
                    // Start a fresh timeline instead of counting the pause as lateness.
                    late_before += pacer.late_frames();
                    pacer = Pacer::new(display.fps);
                }
            }
        }
        let Some(at) = placement else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };

        pacer.wait_next();
        if term.interrupted() {
            break;
        }
        source.render(totals.frames as u32, &mut frame);
        let encoded = renderer.encode(&frame.cells, width, height, &frame.palette, at);
        let result = if need_clear {
            need_clear = false;
            let mut with_clear = b"\x1b[0;97;40m\x1b[2J".to_vec();
            with_clear.extend_from_slice(encoded);
            totals.bytes += with_clear.len() as u64;
            term.present(&with_clear)
        } else {
            totals.bytes += encoded.len() as u64;
            term.present(encoded)
        };
        if let Err(e) = result {
            failure = Some(format!("writing to the terminal failed: {e}"));
            break;
        }
        totals.frames += 1;
        let shown_at = Instant::now();
        frame_times = Some((frame_times.map_or(shown_at, |t| t.0), shown_at));

        if last_title.map_or(true, |t| t.elapsed() >= Duration::from_millis(500)) {
            last_title = Some(Instant::now());
            let elapsed = started.elapsed().as_secs_f64();
            term.set_title(&format!(
                "PhotonBridge {label} | frame {} | pass {:.2} | late {} | {:.1} fps | q or Ctrl-C stops",
                totals.frames,
                source.passes(totals.frames),
                late_before + pacer.late_frames(),
                if elapsed > 0.0 { totals.frames as f64 / elapsed } else { 0.0 },
            ));
        }
    }

    totals.seconds = started.elapsed().as_secs_f64();
    totals.late = late_before + pacer.late_frames();
    totals.passes = source.passes(totals.frames);
    drop(pacer);
    drop(term); // restores the terminal before anything is printed

    // N frames span N - 1 frame periods.
    let fps = match frame_times {
        Some((first, last)) if totals.frames > 1 && last > first => (totals.frames - 1) as f64 / (last - first).as_secs_f64(),
        _ => 0.0,
    };
    println!("Transmission stopped.");
    println!("  frames shown      {}", totals.frames);
    println!("  late frames       {} (frame slots skipped because the terminal could not keep up)", totals.late);
    println!("  measured rate     {fps:.2} fps between the first and the last frame (asked for {})", display.fps);
    println!("  time              {:.1} s", totals.seconds);
    println!("  passes            {:.2}", totals.passes);
    if totals.frames > 0 {
        let per_frame = totals.bytes / totals.frames;
        println!("  terminal output   {per_frame} bytes per frame, {:.2} MB/s", totals.bytes as f64 / totals.seconds.max(1e-9) / 1e6);
    }
    match failure {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

/// Live fitting helper: one line, redrawn every 200 ms, until the terminal is
/// large enough. Plain ASCII and `\r` only (VT output is not enabled yet).
fn wait_until_it_fits(display: &Display, width: usize, height: usize) -> Result<(), String> {
    let (need_cols, need_rows) = summary::required_terminal(width, height);
    let mut waited = false;
    let mut previous_len = 0usize;
    loop {
        let Some(size) = current_size(display) else {
            return Err("standard output is no longer a terminal".into());
        };
        if place(width, height, size).is_some() {
            if waited {
                println!();
                println!("The terminal is now {} x {}: large enough.", size.cols, size.rows);
            }
            return Ok(());
        }
        if display.assume_size.is_some() {
            return Err(format!("the assumed terminal size {} x {} is smaller than the required {need_cols} x {need_rows}", size.cols, size.rows));
        }
        if !waited {
            waited = true;
            println!();
            println!("The terminal is too small for the picture ({need_cols} columns x {need_rows} rows are needed).");
            println!("To fit it: {FIT_HINT}.");
            println!("Transmission starts by itself as soon as it fits. Ctrl-C quits.");
        }
        let full = format!("now {} x {} | need {need_cols} x {need_rows} | {FIT_HINT}", size.cols, size.rows);
        // Never let the line wrap: a wrapped line cannot be redrawn with `\r`.
        let line: String = full.chars().take((size.cols as usize).saturating_sub(1)).collect();
        let padding = previous_len.saturating_sub(line.len()).min((size.cols as usize).saturating_sub(1 + line.len()));
        previous_len = line.len();
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "\r{line}{}\r", " ".repeat(padding));
        let _ = out.flush();
        drop(out);
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn countdown() {
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "Point the receiver at this window. Starting in");
    for n in (1..=3).rev() {
        let _ = write!(out, " {n}...");
        let _ = out.flush();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = writeln!(out);
}
