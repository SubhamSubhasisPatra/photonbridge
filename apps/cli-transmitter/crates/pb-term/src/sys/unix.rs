//! Unix back end: libc through `extern "C"`, no crate.
#![allow(unsafe_code)]

use std::ffi::c_ulong;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(target_os = "linux", target_os = "android"))]
const TIOCGWINSZ: c_ulong = 0x5413;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const TIOCGWINSZ: c_ulong = 0x4008_7468; // macOS and the BSDs

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
const SIG_DFL: usize = 0;

#[repr(C)]
#[derive(Default)]
struct Winsize {
    row: u16,
    col: u16,
    xpixel: u16,
    ypixel: u16,
}

extern "C" {
    fn ioctl(fd: i32, request: c_ulong, ...) -> i32;
    fn isatty(fd: i32) -> i32;
    fn signal(signum: i32, handler: usize) -> usize;
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_signum: i32) {
    // Only async-signal-safe work: set a flag.
    INTERRUPTED.store(true, Ordering::SeqCst);
}

pub fn window_size() -> Option<(u16, u16)> {
    // SAFETY: isatty takes a file descriptor and has no other preconditions.
    if unsafe { isatty(1) } == 0 {
        return None;
    }
    let mut ws = Winsize::default();
    // SAFETY: TIOCGWINSZ writes one `struct winsize` (four u16) through the pointer.
    let ok = unsafe { ioctl(1, TIOCGWINSZ, &mut ws as *mut Winsize) } == 0;
    if ok && ws.col > 0 && ws.row > 0 {
        return Some((ws.col, ws.row));
    }
    let env = |name: &str| std::env::var(name).ok().and_then(|v| v.trim().parse::<u16>().ok()).filter(|v| *v > 0);
    Some((env("COLUMNS").unwrap_or(80), env("LINES").unwrap_or(24)))
}

pub fn write_stdout(mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        // SAFETY: the pointer and length describe a live, initialised slice.
        let n = unsafe { write(1, bytes.as_ptr(), bytes.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                _ => return Err(err),
            }
        }
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "stdout accepted no bytes"));
        }
        bytes = &bytes[n as usize..];
    }
    Ok(())
}

pub fn enter() -> io::Result<()> {
    INTERRUPTED.store(false, Ordering::SeqCst);
    let handler = on_signal as extern "C" fn(i32) as usize;
    for sig in [SIGINT, SIGTERM, SIGHUP] {
        // SAFETY: the handler is an `extern "C" fn(i32)` that only stores to an atomic.
        unsafe { signal(sig, handler) };
    }
    keys::enable();
    Ok(())
}

pub fn leave() {
    keys::disable();
    for sig in [SIGINT, SIGTERM, SIGHUP] {
        // SAFETY: restoring the default disposition.
        unsafe { signal(sig, SIG_DFL) };
    }
}

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

pub fn poll_quit_key() -> bool {
    keys::poll_quit()
}

pub fn timer_begin() {}
pub fn timer_end() {}

/// Key reading without Enter: the terminal's line discipline is switched to
/// non-canonical, no-echo, non-blocking reads (VMIN = VTIME = 0). `ISIG` stays
/// on, so Ctrl-C still raises SIGINT. Only compiled where the `termios` layout
/// is known for certain; elsewhere Ctrl-C is the only way to stop.
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "x86", target_arch = "arm", target_arch = "riscv64"))
))]
mod keys {
    use std::sync::Mutex;

    /// macOS: `tcflag_t` and `speed_t` are `unsigned long`, NCCS = 20.
    #[cfg(target_os = "macos")]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Termios {
        iflag: u64,
        oflag: u64,
        cflag: u64,
        lflag: u64,
        cc: [u8; 20],
        ispeed: u64,
        ospeed: u64,
        /// Never read by libc; guards against a layout mistake.
        spare: [u64; 8],
    }
    #[cfg(target_os = "macos")]
    mod k {
        pub const ICANON: u64 = 0x100;
        pub const ECHO: u64 = 0x8;
        pub const VMIN: usize = 16;
        pub const VTIME: usize = 17;
    }

    /// Linux (glibc and musl on the listed architectures): `tcflag_t` and
    /// `speed_t` are `unsigned int`, one `c_line` byte, NCCS = 32.
    #[cfg(target_os = "linux")]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Termios {
        iflag: u32,
        oflag: u32,
        cflag: u32,
        lflag: u32,
        line: u8,
        cc: [u8; 32],
        ispeed: u32,
        ospeed: u32,
        /// Never read by libc; guards against a layout mistake.
        spare: [u32; 16],
    }
    #[cfg(target_os = "linux")]
    mod k {
        pub const ICANON: u32 = 0x2;
        pub const ECHO: u32 = 0x8;
        pub const VMIN: usize = 6;
        pub const VTIME: usize = 5;
    }

    const TCSANOW: i32 = 0;

    extern "C" {
        fn isatty(fd: i32) -> i32;
        fn tcgetattr(fd: i32, termios: *mut Termios) -> i32;
        fn tcsetattr(fd: i32, optional_actions: i32, termios: *const Termios) -> i32;
        fn read(fd: i32, buf: *mut u8, count: usize) -> isize;
    }

    static SAVED: Mutex<Option<Termios>> = Mutex::new(None);

    pub fn enable() {
        let Ok(mut saved) = SAVED.lock() else { return };
        if saved.is_some() {
            return;
        }
        // SAFETY: isatty has no preconditions; tcgetattr fills the struct, which is
        // at least as large as the C `struct termios` on these targets (plus spare room).
        unsafe {
            if isatty(0) == 0 {
                return;
            }
            let mut t: Termios = std::mem::zeroed();
            if tcgetattr(0, &mut t) != 0 {
                return;
            }
            let original = t;
            t.lflag &= !(k::ICANON | k::ECHO);
            t.cc[k::VMIN] = 0;
            t.cc[k::VTIME] = 0;
            if tcsetattr(0, TCSANOW, &t) == 0 {
                *saved = Some(original);
            }
        }
    }

    pub fn disable() {
        // try_lock: this also runs from the panic hook.
        let Ok(mut saved) = SAVED.try_lock() else { return };
        if let Some(original) = saved.take() {
            // SAFETY: `original` came from tcgetattr on the same descriptor.
            unsafe { tcsetattr(0, TCSANOW, &original) };
        }
    }

    pub fn poll_quit() -> bool {
        let active = SAVED.try_lock().map(|s| s.is_some()).unwrap_or(false);
        if !active {
            return false;
        }
        let mut buf = [0u8; 32];
        // SAFETY: reads at most `buf.len()` bytes into `buf`; VMIN = VTIME = 0 makes it return at once.
        let n = unsafe { read(0, buf.as_mut_ptr(), buf.len()) };
        if n <= 0 {
            return false;
        }
        let got = &buf[..n as usize];
        // A lone Esc quits; an escape sequence (arrow key, ...) does not.
        got.iter().any(|b| *b == b'q' || *b == b'Q') || got == [0x1b]
    }
}

#[cfg(not(any(
    target_os = "macos",
    all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "x86", target_arch = "arm", target_arch = "riscv64"))
)))]
mod keys {
    pub fn enable() {}
    pub fn disable() {}
    pub fn poll_quit() -> bool {
        false
    }
}
