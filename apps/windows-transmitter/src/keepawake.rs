//! Keep the display (and the machine) awake while frames are being shown.

use std::marker::PhantomData;

/// While alive, the display does not dim, blank or sleep.
///
/// On Windows this is a per-thread request, so the guard must be created and
/// dropped on the same thread; it is `!Send` to enforce that.
pub struct KeepAwake {
    #[cfg(target_os = "macos")]
    caffeinate: Option<std::process::Child>,
    _not_send: PhantomData<*const ()>,
}

impl KeepAwake {
    #[cfg(windows)]
    pub fn new() -> KeepAwake {
        use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
        // SAFETY: plain Win32 call without pointer arguments.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        KeepAwake { _not_send: PhantomData }
    }

    /// macOS (smoke-test builds): hold a display-sleep assertion through the
    /// system's `caffeinate` tool, tied to this process.
    #[cfg(target_os = "macos")]
    pub fn new() -> KeepAwake {
        use std::process::{Command, Stdio};
        let caffeinate = Command::new("/usr/bin/caffeinate")
            .args(["-d", "-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        KeepAwake { caffeinate, _not_send: PhantomData }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn new() -> KeepAwake {
        KeepAwake { _not_send: PhantomData }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
            // SAFETY: plain Win32 call; clears the request made in `new`.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
        #[cfg(target_os = "macos")]
        if let Some(mut child) = self.caffeinate.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Raise the calling thread's priority a little so that presentation is not
/// starved by background work. Windows only; a no-op elsewhere.
pub fn boost_current_thread() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
        // SAFETY: the pseudo-handle from GetCurrentThread is always valid.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    }
}

/// When a release build (GUI subsystem, no console of its own) is started
/// from a terminal for one of the command-line modes, attach to that
/// terminal so that the output is visible. Redirected output keeps working.
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        // SAFETY: plain Win32 call; failure (no parent console) is harmless.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}
