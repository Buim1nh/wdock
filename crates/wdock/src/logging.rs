//! Minimal file logger: one line per record, flushed immediately so a crash
//! never loses the lines that explain it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Mutex;

use log::{LevelFilter, Log, Metadata, Record};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Logs larger than this are rotated to `<name>.old` at startup.
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

struct FileLogger {
    file: Mutex<File>,
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let t = unsafe { GetLocalTime() };
        let line = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{:5}] {}: {}\n",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds,
            record.level(),
            record.target(),
            record.args()
        );
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(line.as_bytes());
        }
        #[cfg(debug_assertions)]
        eprint!("{line}");
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
    }
}

pub fn init(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let _ = fs::rename(path, path.with_extension("log.old"));
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let logger = Box::leak(Box::new(FileLogger { file: Mutex::new(file) }));
    log::set_logger(logger).map_err(io::Error::other)?;
    log::set_max_level(if cfg!(debug_assertions) { LevelFilter::Debug } else { LevelFilter::Info });

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        default_hook(info);
    }));
    Ok(())
}

/// Private (committed, unshared) memory of this process in MB.
pub fn private_mb() -> f64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS, counters.cb) };
    if ok.is_err() { 0.0 } else { counters.PrivateUsage as f64 / 1_048_576.0 }
}

pub fn mem(stage: &str) {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    let loaded = ["Windows.UI.Xaml.dll", "StartTileData.dll", "D3D10Warp.dll", "d2d1.dll", "Windows.Storage.dll", "shell32.dll", "windowsudk.shellcommon.dll", "Windows.StateRepository.dll", "d3dcompiler_47.dll", "iertutil.dll", "icu.dll"]
        .iter()
        .filter(|m| {
            let w: Vec<u16> = m.encode_utf16().chain([0]).collect();
            unsafe { GetModuleHandleW(windows::core::PCWSTR(w.as_ptr())) }.is_ok()
        })
        .copied()
        .collect::<Vec<_>>()
        .join(",");
    log::info!("MEM {stage}: {:.1} MB private; {loaded}", private_mb());
}
