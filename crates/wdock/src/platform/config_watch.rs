//! Watches `%APPDATA%\wdock` so edits to `config.toml` apply without a
//! restart. A blocking directory change notification on one worker thread:
//! nothing runs while the folder is untouched.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::HSTRING;

/// Editors save in bursts (truncate, write, rename); act once it settles.
const SETTLE: Duration = Duration::from_millis(300);

fn stamp(path: &PathBuf) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Posts `msg` to `hwnd` each time the config file's time or size changes.
pub fn start(hwnd: HWND, msg: u32) {
    let file = crate::model::config::path();
    let Some(dir) = file.parent().map(PathBuf::from) else { return };
    let hwnd = hwnd.0 as isize;
    let spawned = std::thread::Builder::new().name("config-watch".into()).spawn(move || {
        let handle = match unsafe {
            FindFirstChangeNotificationW(
                &HSTRING::from(dir.as_os_str()),
                false,
                FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
            )
        } {
            Ok(handle) => handle,
            Err(err) => {
                log::warn!("cannot watch {}: {err}; config edits apply after a restart", dir.display());
                return;
            }
        };
        let mut last = stamp(&file);
        loop {
            if unsafe { WaitForSingleObject(handle, INFINITE) } != WAIT_OBJECT_0 {
                break;
            }
            std::thread::sleep(SETTLE);
            let now = stamp(&file);
            if now.is_some() && now != last {
                last = now;
                let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) };
            }
            if unsafe { FindNextChangeNotification(handle) }.is_err() {
                break;
            }
        }
        log::warn!("config watcher stopped");
        let _ = unsafe { FindCloseChangeNotification(handle) };
    });
    if let Err(err) = spawned {
        log::warn!("config watcher thread: {err}");
    }
}
