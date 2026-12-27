//! C ABI over the PhotonBridge cores.
//!
//! The macOS transmitter and the iOS receiver are Swift applications; this
//! crate is the only thing they link. The matching header is
//! `include/photon.h`.
//!
//! Conventions: every function is safe to call with NULL handles (it then
//! does nothing or reports failure), strings are NUL-terminated UTF-8, and
//! no function ever unwinds into the caller.

use photon_archive::scan;
use photon_codec::{ImageFrame, PixelFormat, PixelOrder, Profile};
use photon_decoder::{DemodConfig, FrameReport, RxConfig, RxSession};
use photon_renderer::{TxOptions, TxScratch, TxSession};
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub struct PbTx {
    session: TxSession,
    scratch: Mutex<TxScratch>,
}

pub struct PbRx {
    session: Mutex<RxSession>,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct PbTxInfo {
    pub source_symbols: u64,
    pub frames_per_pass: u64,
    pub object_len: u64,
    pub file_bytes: u64,
    pub pack_seconds: f64,
    pub fec_setup_seconds: f64,
    pub session_id: u32,
    pub width: u32,
    pub height: u32,
    pub tiles: u32,
    pub symbol_size: u32,
    pub files: u32,
    pub payload_bytes_per_frame: u32,
    pub raw_bits_per_frame: u32,
    pub skipped: u32,
    pub cell_px: u8,
    pub module_px: u8,
    pub modulation: u8,
    pub rs_parity: u8,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct PbRxFrame {
    pub corners: [f32; 8],
    pub progress: f32,
    pub tiles_ok: u32,
    pub tiles_total: u32,
    pub new_symbols: u32,
    pub locked: u8,
    pub state: u8,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct PbRxStatus {
    pub frames_seen: u64,
    pub frames_locked: u64,
    pub frames_with_data: u64,
    pub tiles_ok: u64,
    pub tiles_failed: u64,
    pub packets_duplicate: u64,
    pub symbols_received: u64,
    pub symbols_needed: u64,
    pub object_len: u64,
    pub corrected_bytes: u64,
    pub coded_bytes: u64,
    pub display_frames_seen: u64,
    pub file_bytes: u64,
    pub test_tiles_ok: u64,
    pub test_tiles_bad: u64,
    pub test_bytes: u64,
    pub transfer_seconds: f64,
    pub verify_seconds: f64,
    pub transport_bps: f64,
    pub goodput_bps: f64,
    pub display_frame_loss: f64,
    pub channel_byte_error_rate: f64,
    pub progress: f32,
    pub scale: f32,
    pub session_id: u32,
    pub files: u32,
    pub state: u8,
    pub has_descriptor: u8,
    pub cell_px: u8,
    pub module_px: u8,
    pub modulation: u8,
    pub rs_parity: u8,
}

const VERSION: &CStr = c"PhotonBridge 0.1.0 (protocol PB/1)";

// Listed most robust first, in the order of `Profile::ALL`. Applications key
// their settings on the name, never on the index.
const PROFILE_NAMES: [&CStr; 8] = [c"safe", c"sturdy", c"prototype", c"robust", c"balanced", c"fast", c"dense", c"extreme"];
// Bytes per frame are the fountain payload (`TxInfo::payload_bytes_per_frame`):
// `safe` carries 1296 on every display, `sturdy` 2304 (module 4, e.g. a Retina
// MacBook panel at 2x) to 2976 (1920x1080); see the
// `documented_capacities_of_the_large_cell_profiles` test in photon-codec.
const PROFILE_SUMMARIES: [&CStr; 8] = [
    c"Largest cells (2 modules), black/white. Works when the screen is small in the picture or slightly out of focus. About 1.3 kB per frame: 1 MB in about 80 s at 10 frames per second.",
    c"Large cells (4/3 module), black/white. Start here. 2.3 to 3 kB per frame: 1 MB in 35 to 45 s at 10 frames per second.",
    c"4 px cells, black/white. Needs a sharp image of a screen that fills the picture.",
    c"4 px cells, 8 colours. Most tolerant colour mode.",
    c"3 px cells, 8 colours.",
    c"2 px cells, 8 colours. Needs a sharp, steady 4K image.",
    c"3 px cells, 64 colours. Needs accurate colour.",
    c"2 px cells, 64 colours. Research setting.",
];

unsafe fn str_arg(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    CStr::from_ptr(p).to_str().ok().map(|s| s.to_owned())
}

unsafe fn paths_arg(paths: *const *const c_char, count: usize) -> Option<Vec<PathBuf>> {
    if paths.is_null() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(PathBuf::from(str_arg(*paths.add(i))?));
    }
    Some(out)
}

unsafe fn write_str(text: &str, buf: *mut c_char, len: usize) -> usize {
    if !buf.is_null() && len > 0 {
        let n = text.len().min(len - 1);
        std::ptr::copy_nonoverlapping(text.as_ptr(), buf as *mut u8, n);
        *buf.add(n) = 0;
    }
    text.len()
}

#[no_mangle]
pub extern "C" fn pb_version() -> *const c_char {
    VERSION.as_ptr()
}

#[no_mangle]
pub extern "C" fn pb_profile_count() -> u32 {
    Profile::ALL.len() as u32
}

#[no_mangle]
pub extern "C" fn pb_profile_name(index: u32) -> *const c_char {
    PROFILE_NAMES.get(index as usize).map(|s| s.as_ptr()).unwrap_or(std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pb_profile_summary(index: u32) -> *const c_char {
    PROFILE_SUMMARIES.get(index as usize).map(|s| s.as_ptr()).unwrap_or(std::ptr::null())
}

/// # Safety
/// `paths` must point to `count` valid C strings; the out pointers may be NULL.
#[no_mangle]
pub unsafe extern "C" fn pb_scan(paths: *const *const c_char, count: usize, files: *mut u64, dirs: *mut u64, bytes: *mut u64) -> i32 {
    let Some(paths) = paths_arg(paths, count) else { return -1 };
    match catch_unwind(|| scan(&paths)) {
        Ok(Ok(s)) => {
            if !files.is_null() {
                *files = s.files as u64;
            }
            if !dirs.is_null() {
                *dirs = s.dirs as u64;
            }
            if !bytes.is_null() {
                *bytes = s.bytes;
            }
            0
        }
        _ => -1,
    }
}

fn tx_options(profile: &str, display_w: u32, display_h: u32, rs_parity: i32, bgra: bool) -> Result<TxOptions, String> {
    let base = Profile::by_name(profile).ok_or_else(|| format!("unknown profile \"{profile}\""))?;
    let mut p = base.for_display(display_w, display_h);
    if p.module_px < 2 {
        return Err(format!("display area {display_w}x{display_h} is too small (640x360 minimum)"));
    }
    if rs_parity >= 0 {
        p.rs_parity = rs_parity.clamp(0, 128) as u8 & !1;
    }
    Ok(TxOptions { profile: p, order: if bgra { PixelOrder::Bgra } else { PixelOrder::Rgba }, ..Default::default() })
}

unsafe fn finish_tx(result: std::thread::Result<Result<TxSession, String>>, err: *mut c_char, err_len: usize) -> *mut PbTx {
    match result {
        Ok(Ok(session)) => {
            let scratch = Mutex::new(session.scratch());
            Box::into_raw(Box::new(PbTx { session, scratch }))
        }
        Ok(Err(e)) => {
            write_str(&e, err, err_len);
            std::ptr::null_mut()
        }
        Err(_) => {
            write_str("internal error while preparing the transmission", err, err_len);
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `paths` must point to `count` valid C strings, `profile` to a C string and
/// `err` to `err_len` writable bytes (or be NULL).
#[no_mangle]
pub unsafe extern "C" fn pb_tx_create(
    paths: *const *const c_char,
    count: usize,
    profile: *const c_char,
    display_w: u32,
    display_h: u32,
    rs_parity: i32,
    bgra: bool,
    err: *mut c_char,
    err_len: usize,
) -> *mut PbTx {
    let (Some(paths), Some(profile)) = (paths_arg(paths, count), str_arg(profile)) else {
        write_str("invalid arguments", err, err_len);
        return std::ptr::null_mut();
    };
    let result = catch_unwind(|| {
        let opts = tx_options(&profile, display_w, display_h, rs_parity, bgra)?;
        TxSession::from_paths(&paths, &opts).map_err(|e| e.to_string())
    });
    finish_tx(result, err, err_len)
}

/// # Safety
/// `profile` must be a valid C string; `err` as for [`pb_tx_create`].
#[no_mangle]
pub unsafe extern "C" fn pb_tx_create_test(
    profile: *const c_char,
    display_w: u32,
    display_h: u32,
    rs_parity: i32,
    bgra: bool,
    err: *mut c_char,
    err_len: usize,
) -> *mut PbTx {
    let Some(profile) = str_arg(profile) else {
        write_str("invalid arguments", err, err_len);
        return std::ptr::null_mut();
    };
    let result = catch_unwind(|| {
        let opts = tx_options(&profile, display_w, display_h, rs_parity, bgra)?;
        TxSession::test_pattern(&opts).map_err(|e| e.to_string())
    });
    finish_tx(result, err, err_len)
}

/// # Safety
/// `tx` must come from `pb_tx_create*`; `info` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pb_tx_info(tx: *const PbTx, info: *mut PbTxInfo) {
    if tx.is_null() || info.is_null() {
        return;
    }
    let i = (*tx).session.info();
    *info = PbTxInfo {
        source_symbols: i.source_symbols,
        frames_per_pass: i.frames_per_pass,
        object_len: i.object_len,
        file_bytes: i.file_bytes,
        pack_seconds: i.pack_seconds,
        fec_setup_seconds: i.fec_setup_seconds,
        session_id: i.session_id,
        width: i.width,
        height: i.height,
        tiles: i.tiles as u32,
        symbol_size: i.symbol_size as u32,
        files: i.files as u32,
        payload_bytes_per_frame: i.payload_bytes_per_frame as u32,
        raw_bits_per_frame: i.raw_bits_per_frame as u32,
        skipped: i.skipped.len() as u32,
        cell_px: i.descriptor.cell_px,
        module_px: i.descriptor.module_px,
        modulation: i.descriptor.modulation as u8,
        rs_parity: i.descriptor.rs_parity,
    };
}

/// # Safety
/// `out` must point to `out_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn pb_tx_render(tx: *const PbTx, frame_seq: u32, out: *mut u8, out_len: usize, stride: usize) -> i32 {
    if tx.is_null() || out.is_null() {
        return -1;
    }
    let tx = &*tx;
    let info = tx.session.info();
    let (w, h) = (info.width as usize, info.height as usize);
    if stride < w * 4 || out_len < stride * (h - 1) + w * 4 {
        return -2;
    }
    let buf = std::slice::from_raw_parts_mut(out, out_len);
    let ok = catch_unwind(AssertUnwindSafe(|| {
        let mut scratch = tx.scratch.lock().unwrap_or_else(|p| p.into_inner());
        tx.session.render(frame_seq, &mut scratch, buf, stride);
    }));
    if ok.is_ok() { 0 } else { -3 }
}

/// # Safety
/// `tx` must come from `pb_tx_create*` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn pb_tx_free(tx: *mut PbTx) {
    if !tx.is_null() {
        drop(Box::from_raw(tx));
    }
}

/// # Safety
/// `output_dir` must be a valid C string.
#[no_mangle]
pub unsafe extern "C" fn pb_rx_create(output_dir: *const c_char, equalize: bool) -> *mut PbRx {
    let Some(dir) = str_arg(output_dir) else { return std::ptr::null_mut() };
    let cfg = RxConfig { output_dir: PathBuf::from(dir), demod: DemodConfig { equalize, ..Default::default() } };
    Box::into_raw(Box::new(PbRx { session: Mutex::new(RxSession::new(cfg)) }))
}

#[cfg(target_vendor = "apple")]
extern "C" {
    /// `<pthread/qos.h>`: set the quality-of-service class of the calling thread.
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
}

/// Worker threads of the receiver's own pool.
const RX_POOL_THREADS: usize = 4;

/// The pool every receiver frame is processed in, created on first use.
///
/// Frames arrive on a camera queue that is not a rayon thread. With the
/// global pool the caller would park while default-priority workers do the
/// work; on a phone those may be scheduled on efficiency cores. A dedicated
/// pool of a few user-initiated threads keeps decode time predictable. `None`
/// when the threads could not be created: the global pool is used instead.
fn rx_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(RX_POOL_THREADS)
            .thread_name(|i| format!("photon-rx-{i}"))
            .start_handler(|_| {
                // QOS_CLASS_USER_INITIATED
                #[cfg(target_vendor = "apple")]
                unsafe {
                    pthread_set_qos_class_self_np(0x19, 0);
                }
            })
            .build()
            .ok()
    })
    .as_ref()
}

unsafe fn push(rx: *mut PbRx, img: Option<ImageFrame>, timestamp: f64, out: *mut PbRxFrame) -> i32 {
    let Some(img) = img else { return -2 };
    let rx = &*rx;
    let report: std::thread::Result<FrameReport> = catch_unwind(AssertUnwindSafe(|| {
        let work = || rx.session.lock().unwrap_or_else(|p| p.into_inner()).push_frame(&img, timestamp);
        match rx_pool() {
            Some(pool) => pool.install(work),
            None => work(),
        }
    }));
    let Ok(r) = report else { return -3 };
    if !out.is_null() {
        let mut corners = [0f32; 8];
        for (i, c) in r.corners.iter().enumerate() {
            corners[i * 2] = c[0];
            corners[i * 2 + 1] = c[1];
        }
        *out = PbRxFrame {
            corners,
            progress: r.progress,
            tiles_ok: r.tiles_ok,
            tiles_total: r.tiles_total,
            new_symbols: r.new_symbols,
            locked: r.locked as u8,
            state: r.state as u8,
        };
    }
    0
}

/// # Safety
/// `y` must hold `y_stride * height` bytes and `cbcr`
/// `cbcr_stride * ceil(height / 2)` bytes, both valid for the call.
#[no_mangle]
pub unsafe extern "C" fn pb_rx_push_nv12(
    rx: *mut PbRx,
    y: *const u8,
    y_stride: usize,
    cbcr: *const u8,
    cbcr_stride: usize,
    width: u32,
    height: u32,
    full_range: bool,
    timestamp: f64,
    out: *mut PbRxFrame,
) -> i32 {
    if rx.is_null() || y.is_null() || cbcr.is_null() || width < 2 || height < 2 {
        return -1;
    }
    let (w, h) = (width as usize, height as usize);
    if y_stride < w || cbcr_stride < w.div_ceil(2) * 2 {
        return -2;
    }
    let ys = std::slice::from_raw_parts(y, y_stride * (h - 1) + w);
    let cs = std::slice::from_raw_parts(cbcr, cbcr_stride * (h.div_ceil(2) - 1) + w.div_ceil(2) * 2);
    push(rx, ImageFrame::nv12(width, height, full_range, ys, y_stride, cs, cbcr_stride), timestamp, out)
}

/// # Safety
/// `data` must hold `stride * height` bytes valid for the call.
#[no_mangle]
pub unsafe extern "C" fn pb_rx_push_bgra(rx: *mut PbRx, data: *const u8, stride: usize, width: u32, height: u32, timestamp: f64, out: *mut PbRxFrame) -> i32 {
    if rx.is_null() || data.is_null() || width == 0 || height == 0 {
        return -1;
    }
    let (w, h) = (width as usize, height as usize);
    if stride < w * 4 {
        return -2;
    }
    let px = std::slice::from_raw_parts(data, stride * (h - 1) + w * 4);
    push(rx, ImageFrame::packed(width, height, PixelFormat::Bgra8, px, stride), timestamp, out)
}

/// # Safety
/// `rx` must come from `pb_rx_create`; `status` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pb_rx_status(rx: *const PbRx, status: *mut PbRxStatus) {
    if rx.is_null() || status.is_null() {
        return;
    }
    let guard = (*rx).session.lock().unwrap_or_else(|p| p.into_inner());
    let s = guard.status();
    let d = s.descriptor;
    *status = PbRxStatus {
        frames_seen: s.frames_seen,
        frames_locked: s.frames_locked,
        frames_with_data: s.frames_with_data,
        tiles_ok: s.tiles_ok,
        tiles_failed: s.tiles_failed,
        packets_duplicate: s.packets_duplicate,
        symbols_received: s.symbols_received,
        symbols_needed: s.symbols_needed,
        object_len: s.object_len,
        corrected_bytes: s.corrected_bytes,
        coded_bytes: s.coded_bytes,
        display_frames_seen: s.display_frames_seen,
        file_bytes: s.file_bytes,
        test_tiles_ok: s.test_tiles_ok,
        test_tiles_bad: s.test_tiles_bad,
        test_bytes: s.test_bytes,
        transfer_seconds: s.transfer_seconds(),
        verify_seconds: s.verify_seconds,
        transport_bps: s.transport_bps(),
        goodput_bps: s.goodput_bps(),
        display_frame_loss: s.display_frame_loss(),
        channel_byte_error_rate: s.channel_byte_error_rate(),
        progress: s.progress(),
        scale: s.scale,
        session_id: s.session_id,
        files: s.files as u32,
        state: s.state as u8,
        has_descriptor: d.is_some() as u8,
        cell_px: d.map(|d| d.cell_px).unwrap_or(0),
        module_px: d.map(|d| d.module_px).unwrap_or(0),
        modulation: d.map(|d| d.modulation as u8).unwrap_or(0),
        rs_parity: d.map(|d| d.rs_parity).unwrap_or(0),
    };
}

/// # Safety
/// `buf` must point to `len` writable bytes (or be NULL).
#[no_mangle]
pub unsafe extern "C" fn pb_rx_output_dir(rx: *const PbRx, buf: *mut c_char, len: usize) -> usize {
    if rx.is_null() {
        return 0;
    }
    let guard = (*rx).session.lock().unwrap_or_else(|p| p.into_inner());
    let text = guard.status().output_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    write_str(&text, buf, len)
}

/// # Safety
/// `buf` must point to `len` writable bytes (or be NULL).
#[no_mangle]
pub unsafe extern "C" fn pb_rx_message(rx: *const PbRx, buf: *mut c_char, len: usize) -> usize {
    if rx.is_null() {
        return 0;
    }
    let guard = (*rx).session.lock().unwrap_or_else(|p| p.into_inner());
    write_str(&guard.status().message, buf, len)
}

/// # Safety
/// `rx` must come from `pb_rx_create`.
#[no_mangle]
pub unsafe extern "C" fn pb_rx_reset(rx: *mut PbRx) {
    if !rx.is_null() {
        (*rx).session.lock().unwrap_or_else(|p| p.into_inner()).reset();
    }
}

/// # Safety
/// `rx` must come from `pb_rx_create` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn pb_rx_free(rx: *mut PbRx) {
    if !rx.is_null() {
        drop(Box::from_raw(rx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn profile_tables_match_the_codec() {
        assert_eq!(pb_profile_count() as usize, PROFILE_NAMES.len());
        assert_eq!(pb_profile_count() as usize, PROFILE_SUMMARIES.len());
        for (i, p) in Profile::ALL.iter().enumerate() {
            let name = unsafe { CStr::from_ptr(pb_profile_name(i as u32)) }.to_str().unwrap();
            assert_eq!(name, p.name);
            assert!(!pb_profile_summary(i as u32).is_null());
        }
        // most robust first; the first two are the large-cell profiles
        let listed: Vec<&str> = (0..pb_profile_count()).map(|i| unsafe { CStr::from_ptr(pb_profile_name(i)) }.to_str().unwrap()).collect();
        assert_eq!(listed, ["safe", "sturdy", "prototype", "robust", "balanced", "fast", "dense", "extreme"]);
        assert!(pb_profile_name(99).is_null());
        assert!(pb_profile_summary(99).is_null());
    }

    #[test]
    fn struct_layouts_match_the_header() {
        // sizes implied by include/photon.h on LP64 targets
        assert_eq!(std::mem::size_of::<PbTxInfo>(), 88);
        assert_eq!(std::mem::size_of::<PbRxFrame>(), 52);
        assert_eq!(std::mem::size_of::<PbRxStatus>(), 200);
    }

    /// Files -> frames -> (pixels fed straight back) -> files, all through
    /// the C interface.
    #[test]
    fn loopback_through_the_c_interface() {
        let base = std::env::temp_dir().join(format!("pb-ffi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src/project");
        std::fs::create_dir_all(src.join("docs")).unwrap();
        std::fs::write(src.join("main.rs"), "fn main() {}\n".repeat(4000)).unwrap();
        std::fs::write(src.join("docs/notes.md"), b"# notes\n").unwrap();
        let blob: Vec<u8> = (0..200_000u32).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect();
        std::fs::write(src.join("blob.bin"), &blob).unwrap();

        let path = CString::new(src.to_str().unwrap()).unwrap();
        let paths = [path.as_ptr()];
        let profile = CString::new("balanced").unwrap();
        let mut err = [0 as c_char; 256];
        unsafe {
            let (mut files, mut dirs, mut bytes) = (0u64, 0u64, 0u64);
            assert_eq!(pb_scan(paths.as_ptr(), 1, &mut files, &mut dirs, &mut bytes), 0);
            assert_eq!(files, 3);
            assert!(bytes > 200_000);

            let tx = pb_tx_create(paths.as_ptr(), 1, profile.as_ptr(), 1920, 1080, -1, true, err.as_mut_ptr(), err.len());
            assert!(!tx.is_null(), "{:?}", CStr::from_ptr(err.as_ptr()));
            let mut info = PbTxInfo::default();
            pb_tx_info(tx, &mut info);
            assert_eq!((info.width, info.height, info.files), (1920, 1080, 3));
            assert_eq!(info.file_bytes, bytes);

            let out_dir = CString::new(base.join("out").to_str().unwrap()).unwrap();
            let rx = pb_rx_create(out_dir.as_ptr(), true);
            let stride = info.width as usize * 4 + 64;
            let mut px = vec![0u8; stride * info.height as usize];
            let mut frame = PbRxFrame::default();
            for seq in 0..200u32 {
                assert_eq!(pb_tx_render(tx, seq, px.as_mut_ptr(), px.len(), stride), 0);
                assert_eq!(pb_rx_push_bgra(rx, px.as_ptr(), stride, info.width, info.height, seq as f64 / 30.0, &mut frame), 0);
                assert_eq!(frame.locked, 1);
                if frame.state == 2 {
                    break;
                }
            }
            assert_eq!(frame.state, 2, "transfer did not complete");
            let mut st = PbRxStatus::default();
            pb_rx_status(rx, &mut st);
            assert_eq!((st.files, st.file_bytes, st.session_id), (3, bytes, info.session_id));
            assert!(st.goodput_bps > 0.0);
            let mut dir = [0 as c_char; 1024];
            assert!(pb_rx_output_dir(rx, dir.as_mut_ptr(), dir.len()) > 0);
            let root = PathBuf::from(CStr::from_ptr(dir.as_ptr()).to_str().unwrap());
            assert_eq!(std::fs::read(root.join("project/blob.bin")).unwrap(), blob);
            assert_eq!(std::fs::read(root.join("project/docs/notes.md")).unwrap(), b"# notes\n");

            // too-small buffers and bad profiles are refused, not crashed on
            assert_eq!(pb_tx_render(tx, 0, px.as_mut_ptr(), 100, stride), -2);
            let bad = CString::new("nope").unwrap();
            assert!(pb_tx_create_test(bad.as_ptr(), 1920, 1080, -1, true, err.as_mut_ptr(), err.len()).is_null());
            assert!(CStr::from_ptr(err.as_ptr()).to_str().unwrap().contains("unknown profile"));
            pb_rx_free(rx);
            pb_tx_free(tx);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
