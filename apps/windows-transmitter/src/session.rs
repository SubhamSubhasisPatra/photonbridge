//! What to send and how: the choices offered by the control window, and the
//! glue that turns them into a prepared [`TxSession`].
//!
//! Nothing here touches the encoding. A session is built by `photon-renderer`
//! from a [`Profile`] and a list of paths; this module only decides *which*
//! profile and paths.

use crate::util;
use photon_codec::{PixelOrder, Profile};
use photon_renderer::{TxError, TxInfo, TxOptions, TxSession};
use std::fmt::Write as _;
use std::path::PathBuf;

/// Pixel byte order requested from the core. The GPU texture is
/// `Rgba8Unorm`, so the frame bytes are uploaded exactly as rendered.
pub const FRAME_ORDER: PixelOrder = PixelOrder::Rgba;

/// Name of the profile selected by default: black and white cells of 4/3
/// module, the profile a first link is most likely to work with. `safe` is
/// the fallback when nothing decodes.
pub const DEFAULT_PROFILE: &str = "sturdy";

/// Reed-Solomon parity bytes per codeword; `None` keeps the profile's value.
pub const PARITY_CHOICES: [Option<u8>; 5] = [None, Some(16), Some(32), Some(48), Some(64)];

/// Display refreshes each data frame is held for. At 60 Hz these are
/// 60 / 30 / 20 / 15 / 10 / 5 data frames per second.
pub const HOLD_CHOICES: [u32; 6] = [1, 2, 3, 4, 6, 12];
/// 10 data frames per second at 60 Hz: slow panels blend consecutive frames
/// at 30, and a first link matters more than speed.
pub const DEFAULT_HOLD: u32 = 6;

/// Stop automatically once this multiple of the source data has been shown;
/// `None` transmits until stopped.
pub const STOP_CHOICES: [Option<f64>; 5] = [None, Some(1.5), Some(2.0), Some(3.0), Some(5.0)];

/// Smallest display that can carry a frame at all (module size 2).
pub const MIN_DISPLAY: (u32, u32) = (640, 360);

/// One-line description of a built-in profile.
pub fn profile_blurb(name: &str) -> &'static str {
    // Bytes per frame are `TxInfo::payload_bytes_per_frame`: 1296 for `safe`
    // on every display, 2976 for `sturdy` at 1920x1080 (2304 at module 4).
    // Kept to one line of the settings card, like the others.
    match name {
        "safe" => "Largest cells. For a small or slightly blurred screen image. 1.3 kB per frame.",
        "sturdy" => "Large cells. Start here. About 3 kB per frame: 1 MB in about 35 s at 10 fps.",
        "prototype" => "4 px cells, black/white. Needs a sharp, screen-filling camera image.",
        "robust" => "4 px cells, 8 colours. Tolerant of distance, focus and glare.",
        "balanced" => "3 px cells, 8 colours. The usual choice once the link is proven.",
        "fast" => "2 px cells, 8 colours. Needs a sharp, steady camera image.",
        "dense" => "3 px cells, 64 colours. Needs accurate colour: HDR and night light off.",
        "extreme" => "2 px cells, 64 colours. Research setting; expect it to need ideal optics.",
        _ => "",
    }
}

/// Short label for a profile in a picker, e.g. `"balanced - 3 px, 8 colours"`
/// or, for the profiles whose cells are sized in modules rather than pixels,
/// `"safe - 2 modules, black/white"`.
pub fn profile_label(p: &Profile) -> String {
    let colours = p.modulation.palette_size();
    let palette = if colours == 2 { "black/white".to_string() } else { format!("{colours} colours") };
    let cell = match p.cell_twelfths {
        0 => format!("{} px", p.cell_px),
        t if t % 12 == 0 => format!("{} modules", t / 12),
        t if t % 4 == 0 => format!("{}/3 module", t / 4),
        t => format!("{t}/12 module"),
    };
    format!("{} \u{2013} {cell}, {palette}", p.name)
}

pub fn parity_label(choice: Option<u8>, profile: &Profile) -> String {
    match choice {
        None => format!("Default ({} parity bytes)", profile.rs_parity),
        Some(n) => format!("{n} parity bytes"),
    }
}

pub fn stop_label(choice: Option<f64>) -> String {
    match choice {
        None => "Until stopped".into(),
        Some(x) => format!("{x}\u{00d7} the source data"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Files,
    /// Channel-measurement stream; needs no files.
    TestPattern,
}

/// Everything that determines the prepared session. Two equal requests give
/// sessions with the same geometry and content (the session id differs unless
/// it is pinned).
#[derive(Debug, Clone, PartialEq)]
pub struct PrepRequest {
    pub source: SourceKind,
    pub paths: Vec<PathBuf>,
    pub profile: Profile,
    pub parity: Option<u8>,
    /// Physical pixel size of the display the frames are sized for.
    pub display: (u32, u32),
    /// `None` picks a random session id.
    pub session_id: Option<u32>,
}

impl PrepRequest {
    /// The profile as it will be used: scaled to the display, with the parity
    /// override applied.
    pub fn effective_profile(&self) -> Profile {
        let mut p = self.profile.for_display(self.display.0, self.display.1);
        if let Some(parity) = self.parity {
            p.rs_parity = parity;
        }
        p
    }

    pub fn options(&self) -> TxOptions {
        TxOptions { profile: self.effective_profile(), session_id: self.session_id, order: FRAME_ORDER, ..TxOptions::default() }
    }

    /// Pack, compress and set up the fountain code. Can take seconds for
    /// large inputs; call it off the UI thread.
    pub fn build(&self) -> Result<TxSession, String> {
        let (w, h) = self.display;
        if Profile::module_px_for(w, h) < 2 {
            return Err(format!(
                "A {w}\u{00d7}{h} display is too small: the frame needs at least {}\u{00d7}{} pixels.",
                MIN_DISPLAY.0, MIN_DISPLAY.1
            ));
        }
        let opts = self.options();
        let session = match self.source {
            SourceKind::TestPattern => TxSession::test_pattern(&opts),
            SourceKind::Files => {
                if self.paths.is_empty() {
                    return Err("Add at least one file or folder first.".into());
                }
                TxSession::from_paths(&self.paths, &opts)
            }
        };
        session.map_err(|e: TxError| e.to_string())
    }
}

/// Bytes of one rendered frame (`width * height * 4`).
pub fn frame_len(info: &TxInfo) -> usize {
    info.width as usize * info.height as usize * 4
}

/// Render `frame_seq` into a fresh buffer. For tests and the self-tests; the
/// presentation loop keeps its own preallocated buffers.
pub fn render_frame(session: &TxSession, frame_seq: u32) -> Vec<u8> {
    let info = session.info();
    let mut out = vec![0u8; frame_len(info)];
    let mut scratch = session.scratch();
    session.render(frame_seq, &mut scratch, &mut out, info.width as usize * 4);
    out
}

/// Multi-line, human-readable summary of a prepared session.
pub fn describe(info: &TxInfo, refresh_hz: f64) -> String {
    let mut s = String::new();
    let d = &info.descriptor;
    let _ = writeln!(s, "session id        : {:08x}", info.session_id);
    let _ = writeln!(s, "profile           : {}", info.profile_name);
    let _ = writeln!(
        s,
        "geometry          : {}x{} px, module {} px, cell {} px, {} colours, RS parity {}",
        info.width,
        info.height,
        d.module_px,
        d.cell_px,
        d.modulation.palette_size(),
        d.rs_parity
    );
    let _ = writeln!(s, "tiles per frame   : {} ({}x{}), symbol size {} bytes", info.tiles, d.tiles_x, d.tiles_y, info.symbol_size);
    if info.source_symbols == 0 {
        let _ = writeln!(s, "source            : test pattern (no file data)");
    } else {
        let _ = writeln!(s, "files             : {}", info.files);
        let _ = writeln!(s, "original size     : {} ({} bytes)", util::bytes(info.file_bytes), info.file_bytes);
        let _ = writeln!(s, "archive size      : {} ({} bytes)", util::bytes(info.object_len), info.object_len);
        let _ = writeln!(s, "source symbols    : {}", info.source_symbols);
        let _ = writeln!(s, "frames per pass   : {}", info.frames_per_pass);
        let _ = writeln!(s, "pack / FEC setup  : {:.3} s / {:.3} s", info.pack_seconds, info.fec_setup_seconds);
    }
    let _ = writeln!(s, "payload per frame : {} bytes", info.payload_bytes_per_frame);
    let _ = writeln!(s, "raw bits per frame: {}", info.raw_bits_per_frame);
    for hold in HOLD_CHOICES {
        let fps = refresh_hz / hold as f64;
        let pass = if info.source_symbols == 0 { String::new() } else { format!(", one pass {}", util::duration(info.pass_seconds(fps))) };
        let _ = writeln!(
            s,
            "  at {fps:>4.1} data fps : raw optical {} | max transport {}{pass}",
            util::bitrate(info.raw_bps(fps)),
            util::bitrate(info.payload_bps(fps)),
        );
    }
    if !info.skipped.is_empty() {
        let _ = writeln!(s, "skipped           : {} item(s)", info.skipped.len());
        for item in info.skipped.iter().take(10) {
            let _ = writeln!(s, "  - {item}");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(profile: Profile, display: (u32, u32)) -> PrepRequest {
        PrepRequest { source: SourceKind::TestPattern, paths: Vec::new(), profile, parity: None, display, session_id: Some(0x5042_0001) }
    }

    #[test]
    fn every_profile_builds_for_full_hd_with_every_parity() {
        for p in Profile::ALL {
            assert!(!profile_blurb(p.name).is_empty(), "{} has no description", p.name);
            for parity in PARITY_CHOICES {
                let mut req = pattern(p, (1920, 1080));
                req.parity = parity;
                let tx = req.build().unwrap_or_else(|e| panic!("{} parity {parity:?}: {e}", p.name));
                let info = tx.info();
                assert_eq!((info.width, info.height), (1920, 1080));
                assert_eq!(info.descriptor.rs_parity, parity.unwrap_or(p.rs_parity));
            }
        }
        assert!(Profile::by_name(DEFAULT_PROFILE).is_some());
    }

    #[test]
    fn profiles_are_offered_most_robust_first_with_honest_labels() {
        let names: Vec<&str> = Profile::ALL.iter().map(|p| p.name).collect();
        assert_eq!(names, ["safe", "sturdy", "prototype", "robust", "balanced", "fast", "dense", "extreme"]);
        assert_eq!(profile_label(&Profile::SAFE), "safe \u{2013} 2 modules, black/white");
        assert_eq!(profile_label(&Profile::STURDY), "sturdy \u{2013} 4/3 module, black/white");
        assert_eq!(profile_label(&Profile::BALANCED), "balanced \u{2013} 3 px, 8 colours");
        // the per-frame numbers quoted in the descriptions
        for (display, profile, cell, payload) in
            [((1920, 1080), Profile::SAFE, 12, 1296), ((1280, 720), Profile::SAFE, 8, 1296), ((1920, 1080), Profile::STURDY, 8, 2976), ((1280, 720), Profile::STURDY, 6, 2304)]
        {
            let tx = pattern(profile, display).build().unwrap();
            assert_eq!((tx.info().descriptor.cell_px, tx.info().payload_bytes_per_frame), (cell, payload), "{} @ {display:?}", profile.name);
        }
        // 10 and 5 data frames per second exist at 60 Hz, and 10 is the default
        assert!(HOLD_CHOICES.contains(&6) && HOLD_CHOICES.contains(&12));
        assert_eq!(60 / DEFAULT_HOLD, 10);
    }

    #[test]
    fn frames_fit_odd_displays_and_tiny_ones_are_refused() {
        for display in [(1366, 768), (2560, 1600), (3840, 2160), (640, 360)] {
            let tx = pattern(Profile::BALANCED, display).build().unwrap();
            assert!(tx.info().width <= display.0 && tx.info().height <= display.1, "{display:?}");
        }
        assert!(pattern(Profile::BALANCED, (639, 360)).build().is_err());
        assert!(pattern(Profile::BALANCED, (800, 200)).build().is_err());
    }

    #[test]
    fn rendering_is_deterministic_for_a_pinned_session() {
        let a = pattern(Profile::DENSE, (1920, 1080)).build().unwrap();
        let b = pattern(Profile::DENSE, (1920, 1080)).build().unwrap();
        let (fa, fb) = (render_frame(&a, 3), render_frame(&b, 3));
        assert_eq!(util::fnv1a64(&fa), util::fnv1a64(&fb));
        assert_ne!(util::fnv1a64(&fa), util::fnv1a64(&render_frame(&a, 4)));
        // alpha is opaque everywhere: the frame is drawn without blending
        assert!(fa.chunks_exact(4).all(|px| px[3] == 255));
    }

    #[test]
    fn files_source_requires_paths() {
        let req = PrepRequest { source: SourceKind::Files, ..pattern(Profile::BALANCED, (1920, 1080)) };
        assert!(req.build().is_err());
    }
}
