//! Leaves a trace when wdock is killed from outside. A killed process cannot
//! log anything itself, so:
//!
//! * a marker file exists while the shell runs; finding it at startup means the
//!   last run never got to clean up;
//! * the shell notes when its guard dies (the guard already notes the shell's
//!   exit code), so whichever is killed second records when and how.

use std::ffi::c_void;
use std::path::PathBuf;
use std::{fs, io};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    RegisterWaitForSingleObject, WT_EXECUTEONLYONCE,
};

use crate::platform::wininfo;

fn marker() -> PathBuf {
    crate::paths::local_dir().join("running")
}

/// Marks the shell as running and logs how the last run ended if it did not
/// end by itself.
pub fn started() {
    let path = marker();
    match fs::read_to_string(&path) {
        Ok(pid) => log::warn!(
            "the previous wdock (pid {}) did not shut down: it was killed, crashed or the PC lost power after the last line above",
            pid.trim()
        ),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => log::warn!("could not read {}: {err}", path.display()),
    }
    if let Err(err) = fs::write(&path, std::process::id().to_string()) {
        log::warn!("could not write {}: {err}", path.display());
    }
}

/// The shell is exiting on purpose, or the session is ending.
pub fn ended() {
    let _ = fs::remove_file(marker());
}

/// Logs the guard's exit code if it dies before the shell. Costs nothing while
/// it lives: the thread pool waits on the process handle.
pub fn watch_guard() {
    let Some(pid) = wininfo::parent_process_id() else { return };
    if !wininfo::process_name(pid).eq_ignore_ascii_case("wdock.exe") {
        return;
    }
    let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return;
    };
    let mut wait = HANDLE::default();
    let registered = unsafe {
        RegisterWaitForSingleObject(&mut wait, process, Some(guard_died), Some(process.0), INFINITE, WT_EXECUTEONLYONCE)
    };
    if let Err(err) = registered {
        log::warn!("could not watch the guard: {err}");
        let _ = unsafe { CloseHandle(process) };
    }
}

unsafe extern "system" fn guard_died(process: *mut c_void, _timed_out: bool) {
    let process = HANDLE(process);
    if crate::guard::session_ending() {
        let _ = unsafe { CloseHandle(process) };
        return;
    }
    let mut code = 0;
    match unsafe { GetExitCodeProcess(process, &mut code) } {
        Ok(()) => log::warn!("the guard died (exit code {code:#x}); a crash of wdock will not be recovered until it is started again"),
        Err(err) => log::warn!("the guard died: {err}"),
    }
    let _ = unsafe { CloseHandle(process) };
}
