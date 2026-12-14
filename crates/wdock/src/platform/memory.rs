//! Handing freed memory back to Windows after a popup closes, and noting in
//! the log when the shell's private memory grows, so long runs can be traced
//! without a timer.

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::System::Memory::{GetProcessHeap, HeapCompact, HEAP_FLAGS};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::GetCurrentProcess;

/// Private bytes the last growth note was logged at.
static NOTED: AtomicU64 = AtomicU64::new(0);
/// Growth worth a log line.
const STEP: u64 = 1024 * 1024;

pub fn private_bytes() -> u64 {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    let ok = unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), counters.cb)
    };
    if ok.is_ok() { counters.PrivateUsage as u64 } else { 0 }
}

/// Coalesces free blocks of the process heap so whole free pages go back to
/// Windows. Popups allocate many small strings and lists; without this the
/// heap keeps their pages committed after the popup is gone.
pub fn trim(why: &str) {
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
    note(why);
}

/// Logs private memory when it grew by a megabyte or more since the last note.
pub fn note(why: &str) {
    let now = private_bytes();
    let noted = NOTED.load(Ordering::Relaxed);
    if noted == 0 || now >= noted + STEP {
        NOTED.store(now, Ordering::Relaxed);
        if noted != 0 {
            log::info!("private memory {:.1} MB after {why}", now as f64 / 1048576.0);
        }
    } else if now + STEP < noted {
        NOTED.store(now, Ordering::Relaxed);
    }
}
