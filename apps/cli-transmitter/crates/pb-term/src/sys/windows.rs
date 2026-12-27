//! Windows back end: kernel32 and winmm through `extern "system"`, no crate.
#![allow(unsafe_code)]

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

type Handle = isize;

const STD_INPUT_HANDLE: u32 = -10i32 as u32;
const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
const INVALID_HANDLE_VALUE: Handle = -1;
const ENABLE_PROCESSED_OUTPUT: u32 = 0x0001;
const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
const DISABLE_NEWLINE_AUTO_RETURN: u32 = 0x0008;
const CP_UTF8: u32 = 65001;
const KEY_EVENT: u16 = 0x0001;
const VK_ESCAPE: u16 = 0x1B;
const VK_Q: u16 = 0x51;
/// "Nothing saved" marker for the saved console mode.
const NONE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmallRect {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ScreenBufferInfo {
    size: Coord,
    cursor: Coord,
    attributes: u16,
    window: SmallRect,
    max_window: Coord,
}

/// `INPUT_RECORD` with the union laid out as its `KEY_EVENT_RECORD` member
/// (16 bytes, the size of the largest member).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputRecord {
    event_type: u16,
    _pad: u16,
    key_down: i32,
    repeat: u16,
    virtual_key: u16,
    scan_code: u16,
    character: u16,
    control_keys: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(which: u32) -> Handle;
    fn GetConsoleScreenBufferInfo(console: Handle, info: *mut ScreenBufferInfo) -> i32;
    fn GetConsoleMode(console: Handle, mode: *mut u32) -> i32;
    fn SetConsoleMode(console: Handle, mode: u32) -> i32;
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleOutputCP(code_page: u32) -> i32;
    fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    fn WriteFile(file: Handle, buf: *const u8, len: u32, written: *mut u32, overlapped: *mut core::ffi::c_void) -> i32;
    fn GetNumberOfConsoleInputEvents(console: Handle, count: *mut u32) -> i32;
    fn ReadConsoleInputW(console: Handle, buf: *mut InputRecord, len: u32, read: *mut u32) -> i32;
}

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(period_ms: u32) -> u32;
    fn timeEndPeriod(period_ms: u32) -> u32;
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static SAVED_MODE: AtomicU32 = AtomicU32::new(NONE);
static SAVED_CP: AtomicU32 = AtomicU32::new(0);
static HANDLER_SET: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_ctrl(_event: u32) -> i32 {
    // Ctrl-C, Ctrl-Break, window close, logoff, shutdown: ask the main loop to stop.
    INTERRUPTED.store(true, Ordering::SeqCst);
    1
}

fn stdout_handle() -> Option<Handle> {
    // SAFETY: no preconditions.
    let h = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if h == 0 || h == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(h)
    }
}

pub fn window_size() -> Option<(u16, u16)> {
    let h = stdout_handle()?;
    let mut info = ScreenBufferInfo::default();
    // SAFETY: writes one CONSOLE_SCREEN_BUFFER_INFO through the pointer; fails for non-consoles.
    if unsafe { GetConsoleScreenBufferInfo(h, &mut info) } == 0 {
        return None;
    }
    // The visible window, not the (possibly much taller) scroll-back buffer.
    let cols = i32::from(info.window.right) - i32::from(info.window.left) + 1;
    let rows = i32::from(info.window.bottom) - i32::from(info.window.top) + 1;
    if cols <= 0 || rows <= 0 {
        return None;
    }
    Some((cols as u16, rows as u16))
}

pub fn write_stdout(mut bytes: &[u8]) -> io::Result<()> {
    let h = stdout_handle().ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "no standard output"))?;
    while !bytes.is_empty() {
        let len = bytes.len().min(u32::MAX as usize) as u32;
        let mut written = 0u32;
        // SAFETY: the pointer and length describe a live slice; `written` is a valid out pointer.
        if unsafe { WriteFile(h, bytes.as_ptr(), len, &mut written, core::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "stdout accepted no bytes"));
        }
        bytes = &bytes[(written as usize).min(bytes.len())..];
    }
    Ok(())
}

pub fn enter() -> io::Result<()> {
    INTERRUPTED.store(false, Ordering::SeqCst);
    if let Some(h) = stdout_handle() {
        let mut mode = 0u32;
        // SAFETY: plain console API calls on the process's own output handle.
        unsafe {
            // Fails when stdout is a pipe or file: nothing to configure then.
            if GetConsoleMode(h, &mut mode) != 0 {
                let vt = mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
                if SetConsoleMode(h, vt | DISABLE_NEWLINE_AUTO_RETURN) == 0 && SetConsoleMode(h, vt) == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "this console cannot process VT escape sequences (legacy console); run pbcli in Windows Terminal",
                    ));
                }
                SAVED_MODE.store(mode, Ordering::SeqCst);
                SAVED_CP.store(GetConsoleOutputCP(), Ordering::SeqCst);
                SetConsoleOutputCP(CP_UTF8);
            }
        }
    }
    // SAFETY: the handler is a valid `extern "system"` function for the life of the process.
    if unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) } != 0 {
        HANDLER_SET.store(true, Ordering::SeqCst);
    }
    Ok(())
}

pub fn leave() {
    let mode = SAVED_MODE.swap(NONE, Ordering::SeqCst);
    let cp = SAVED_CP.swap(0, Ordering::SeqCst);
    if let Some(h) = stdout_handle() {
        // SAFETY: restoring values read earlier from the same console.
        unsafe {
            if mode != NONE {
                SetConsoleMode(h, mode);
            }
            if cp != 0 {
                SetConsoleOutputCP(cp);
            }
        }
    }
    if HANDLER_SET.swap(false, Ordering::SeqCst) {
        // SAFETY: removes the handler added in `enter`.
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 0) };
    }
}

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

pub fn poll_quit_key() -> bool {
    // SAFETY: console input API on the process's own input handle; every call
    // fails harmlessly when stdin is not a console.
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE);
        if h == 0 || h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut quit = false;
        for _ in 0..64 {
            let mut pending = 0u32;
            if GetNumberOfConsoleInputEvents(h, &mut pending) == 0 || pending == 0 {
                break;
            }
            let mut record = InputRecord::default();
            let mut read = 0u32;
            if ReadConsoleInputW(h, &mut record, 1, &mut read) == 0 || read == 0 {
                break;
            }
            if record.event_type == KEY_EVENT && record.key_down != 0 && (record.virtual_key == VK_ESCAPE || record.virtual_key == VK_Q) {
                quit = true;
            }
        }
        quit
    }
}

/// Raise the system timer resolution to 1 ms (the default tick is ~15.6 ms,
/// far too coarse for frame pacing).
pub fn timer_begin() {
    // SAFETY: no preconditions; paired with `timer_end`.
    unsafe { timeBeginPeriod(1) };
}

pub fn timer_end() {
    // SAFETY: matches the `timeBeginPeriod(1)` in `timer_begin`.
    unsafe { timeEndPeriod(1) };
}
