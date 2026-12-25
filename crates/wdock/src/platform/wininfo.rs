//! Read-only questions about other processes' windows, plus focus/minimize.
//! Nothing here injects code or sends blocking messages to other processes.

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GA_ROOT, GA_ROOTOWNER, GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW,
    GetShellWindow, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindowAsync, SwitchToThisWindow, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WindowFromPoint,
};
use windows::core::{BSTR, HSTRING, PCWSTR, PWSTR, w};

/// Shell and system surfaces that look like app windows but never belong in a dock.
const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

/// Roughly the Alt+Tab rule: visible, top-level, unowned (or explicitly an app
/// window), not a tool window, not cloaked, has a title, and not ours.
pub fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetAncestor(hwnd, GA_ROOT) != hwnd {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 == 0 {
            if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
                return false;
            }
            if GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid()) {
                return false;
            }
        }
        if is_cloaked(hwnd) || GetWindowTextLengthW(hwnd) == 0 || process_id(hwnd) == GetCurrentProcessId() {
            return false;
        }
    }
    !IGNORED_CLASSES.contains(&class_name(hwnd).as_str())
}

pub fn is_top_level(hwnd: HWND) -> bool {
    unsafe { GetAncestor(hwnd, GA_ROOT) == hwnd }
}

/// The owner at the top of the chain, e.g. the main window of a dialog.
pub fn root_owner(hwnd: HWND) -> HWND {
    unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let ok = unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast::<c_void>(), size_of::<u32>() as u32)
    };
    ok.is_ok() && cloaked != 0
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

pub fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

pub fn monitor(hwnd: HWND) -> HMONITOR {
    unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
}

pub fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// The image name of `pid` (`WhatsApp.exe`), for logs; empty when gone.
pub fn process_name(pid: u32) -> String {
    use windows::Win32::System::Threading::{
        PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, OpenProcess, QueryFullProcessImageNameW,
    };
    if pid == 0 {
        return String::new();
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let name = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len) }
        .ok()
        .map(|()| String::from_utf16_lossy(&buf[..len as usize]));
    let _ = unsafe { CloseHandle(handle) };
    let path = name.unwrap_or_default();
    path.rsplit(['\\', '/']).next().unwrap_or_default().to_owned()
}

/// The process that actually renders a window. UWP apps live in a frame owned by
/// ApplicationFrameHost; the app itself owns the CoreWindow child.
pub fn content_process_id(hwnd: HWND) -> u32 {
    if class_name(hwnd) == "ApplicationFrameWindow"
        && let Ok(core) = unsafe { FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None) } {
            return process_id(core);
        }
    process_id(hwnd)
}

fn explorer_image(path: &str) -> bool {
    path.rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

/// Close the most recently used Explorer window, and terminate other captured
/// processes with every process they started (Electron helpers, background
/// workers). Never terminate an unidentified process: it could be the Windows shell.
pub fn end_tasks(targets: &[(HWND, u32)]) {
    let mut handled = Vec::new();
    let mut explorer_closed = false;
    let shell_pid = process_id(unsafe { GetShellWindow() });
    for &(hwnd, pid) in targets {
        if pid == 0 || pid == unsafe { GetCurrentProcessId() } || content_process_id(hwnd) != pid { continue; }
        if pid == shell_pid || matches!(class_name(hwnd).as_str(), "CabinetWClass" | "ExploreWClass") {
            if !explorer_closed { close(hwnd); explorer_closed = true; }
            continue;
        }
        if handled.contains(&pid) { continue; }
        match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, pid) } {
            Ok(handle) => {
                let mut path = [0u16; 1024];
                let mut len = path.len() as u32;
                let image = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len) };
                if image.is_err() {
                    log::warn!("could not identify task {pid}; skipping termination");
                } else if explorer_image(&String::from_utf16_lossy(&path[..len as usize])) {
                    // A single Explorer process can own multiple windows and the taskbar.
                    if !explorer_closed { close(hwnd); explorer_closed = true; }
                } else if content_process_id(hwnd) == pid {
                    handled.push(pid);
                    // Children first, so none is left to restart the app.
                    for child in descendants(pid) {
                        if child == shell_pid || child == unsafe { GetCurrentProcessId() } || handled.contains(&child) { continue; }
                        handled.push(child);
                        terminate_child(child);
                    }
                    if let Err(error) = unsafe { TerminateProcess(handle, 1) } { log::warn!("could not end task {pid}: {error}"); }
                }
                let _ = unsafe { CloseHandle(handle) };
            }
            Err(error) => log::warn!("could not open task {pid} for termination: {error}"),
        }
    }
}

fn created(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

/// (pid, parent pid) of every running process.
fn process_table() -> Vec<(u32, u32)> {
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return Vec::new() };
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut table = Vec::new();
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        table.push((entry.th32ProcessID, entry.th32ParentProcessID));
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    table
}

/// The process that started this one, if the system still lists it.
pub fn parent_process_id() -> Option<u32> {
    let own = std::process::id();
    process_table().into_iter().find(|&(pid, _)| pid == own).map(|(_, parent)| parent)
}

/// Every process started, directly or not, by `root`, deepest first.
fn descendants(root: u32) -> Vec<u32> {
    let table = process_table();
    let started = |pid: u32| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().and_then(|h| {
        let time = created(h);
        let _ = unsafe { CloseHandle(h) };
        time
    });
    let mut found = Vec::new();
    let mut parents = vec![(root, started(root))];
    while let Some((parent, parent_started)) = parents.pop() {
        for &(pid, ppid) in &table {
            if ppid != parent || pid == root || found.contains(&pid) { continue; }
            // A parent id can be a reused id of a process that already exited:
            // a real child never starts before its parent.
            let pid_started = started(pid);
            if parent_started.zip(pid_started).is_some_and(|(p, c)| c < p) { continue; }
            found.push(pid);
            parents.push((pid, pid_started));
        }
    }
    found.reverse();
    found
}

/// The process of the app that `pid` works for. WebView2 plays an app's sound
/// from its own `msedgewebview2.exe` processes, all with the same path, so go
/// up to the program that started them.
pub fn app_process(pid: u32) -> u32 {
    if !is_webview(&process_name(pid)) {
        return pid;
    }
    let started = |pid: u32| {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let time = created(handle);
        let _ = unsafe { CloseHandle(handle) };
        time
    };
    webview_host(pid, &process_table(), process_name, started)
}

fn is_webview(name: &str) -> bool {
    name.eq_ignore_ascii_case("msedgewebview2.exe")
}

/// `pid` itself when the host exited or a Windows service started the view.
fn webview_host(pid: u32, table: &[(u32, u32)], name: impl Fn(u32) -> String, started: impl Fn(u32) -> Option<u64>) -> u32 {
    let mut at = pid;
    for _ in 0..8 {
        let Some(&(_, parent)) = table.iter().find(|(p, _)| *p == at) else { return pid };
        // A reused id: a real parent never starts after its child.
        if started(parent).zip(started(at)).is_none_or(|(p, c)| p > c) { return pid; }
        let parent_name = name(parent);
        if !is_webview(&parent_name) {
            return if parent_name.is_empty() || parent_name.eq_ignore_ascii_case("svchost.exe") { pid } else { parent };
        }
        at = parent;
    }
    pid
}

#[cfg(test)]
mod webview_tests {
    use super::webview_host;

    #[test]
    fn sound_of_a_web_view_belongs_to_the_app_that_hosts_it() {
        let table = [(10, 4), (20, 10), (21, 20), (30, 5), (31, 30), (40, 99), (50, 60)];
        let name = |pid| match pid {
            10 => "Teams.exe",
            5 => "svchost.exe",
            60 => "Late.exe",
            20 | 21 | 30 | 31 | 40 | 50 => "msedgewebview2.exe",
            _ => "",
        }.to_owned();
        let started = |pid| match pid { 99 => None, 60 => Some(500), pid => Some(u64::from(pid)) };
        assert_eq!(webview_host(21, &table, name, started), 10);
        assert_eq!(webview_host(31, &table, name, started), 31, "started by a service");
        assert_eq!(webview_host(40, &table, name, started), 40, "host is gone");
        assert_eq!(webview_host(50, &table, name, started), 50, "parent id was reused");
    }
}

fn terminate_child(pid: u32) {
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, pid) } {
        Ok(handle) => {
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            let image = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len) };
            if image.is_ok_and(|()| !explorer_image(&String::from_utf16_lossy(&path[..len as usize])))
                && let Err(error) = unsafe { TerminateProcess(handle, 1) } {
                    log::warn!("could not end child task {pid}: {error}");
                }
            let _ = unsafe { CloseHandle(handle) };
        }
        Err(error) => log::debug!("could not open child task {pid}: {error}"),
    }
}

#[cfg(test)]
mod end_task_tests {
    use super::explorer_image;

    #[test]
    fn descendants_cover_the_whole_tree_and_end_with_it() {
        let mut shell = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        let root = shell.id();
        let mut tree = Vec::new();
        for _ in 0..50 {
            tree = super::descendants(root);
            if !tree.is_empty() { break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(!tree.is_empty(), "ping was not found under cmd");
        assert!(!tree.contains(&root) && !tree.contains(&std::process::id()));
        for &pid in &tree { super::terminate_child(pid); }
        let _ = shell.kill();
        let _ = shell.wait();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let alive = super::process_table();
        assert!(tree.iter().all(|pid| !alive.iter().any(|(p, _)| p == pid)), "a child survived");
    }

    #[test]
    fn explorer_is_identified_case_insensitively_for_any_path() {
        assert!(explorer_image(r"C:\Windows\explorer.exe"));
        assert!(explorer_image(r"c:\WINDOWS\EXPLORER.EXE"));
        assert!(explorer_image("C:/Windows/explorer.exe"));
        assert!(!explorer_image(r"C:\Apps\my-explorer.exe"));
        assert!(!explorer_image(r"C:\Apps\explorer.exe.backup"));
    }
}

pub struct ProcessInfo {
    pub exe: String,
    /// Package-assigned AppUserModelID for packaged (Store/MSIX) apps.
    pub package_aumid: Option<String>,
}

pub fn process_info(pid: u32) -> Option<ProcessInfo> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let exe = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .ok()
            .map(|()| String::from_utf16_lossy(&buf[..len as usize]));

        let mut aumid = [0u16; 512];
        let mut aumid_len = aumid.len() as u32;
        let package_aumid = GetApplicationUserModelId(process, &mut aumid_len, Some(PWSTR(aumid.as_mut_ptr())))
            .is_ok()
            .then(|| String::from_utf16_lossy(&aumid[..aumid_len.saturating_sub(1) as usize]));

        let _ = CloseHandle(process);
        Some(ProcessInfo { exe: exe?, package_aumid })
    }
}

/// AppUserModelID set explicitly on the window (browsers' PWAs, multi-app hosts).
pub fn explicit_aumid(hwnd: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = BSTR::try_from(&value).ok()?.to_string();
        (!text.is_empty()).then_some(text)
    }
}

fn version_string(text: &[u16]) -> Option<String> {
    let end = text.iter().position(|&ch| ch == 0).unwrap_or(text.len());
    let text = String::from_utf16_lossy(&text[..end]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The version resource's FileDescription, e.g. "Google Chrome" for chrome.exe.
pub fn file_description(exe: &str) -> Option<String> {
    let path = HSTRING::from(exe);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;

        let mut ptr = std::ptr::null_mut::<c_void>();
        let mut len = 0u32;
        let translation = VerQueryValueW(data.as_ptr().cast(), w!(r"\VarFileInfo\Translation"), &mut ptr, &mut len);
        let lang_cp = if translation.as_bool() && len >= 4 {
            let pair = std::slice::from_raw_parts(ptr as *const u16, 2);
            format!("{:04x}{:04x}", pair[0], pair[1])
        } else {
            "040904b0".to_owned()
        };
        let query = HSTRING::from(format!(r"\StringFileInfo\{lang_cp}\FileDescription"));
        if !VerQueryValueW(data.as_ptr().cast(), PCWSTR(query.as_ptr()), &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        // Some version resources report a length that includes the next field.
        // Keep the read inside the version buffer and stop at the first NUL.
        let start = data.as_ptr() as usize;
        let end = start.checked_add(data.len())?;
        let value = ptr as usize;
        if value < start || value >= end || !value.is_multiple_of(std::mem::align_of::<u16>()) { return None; }
        let available = (end - value) / size_of::<u16>();
        let text = std::slice::from_raw_parts(ptr as *const u16, (len as usize).min(available));
        version_string(text)
    }
}

#[cfg(test)]
mod version_tests {
    use super::version_string;

    #[test]
    fn description_stops_at_first_null_even_when_resource_length_is_too_long() {
        let value: Vec<u16> = "Spotify\0\u{0038}\u{0001}\u{0002}FileV".encode_utf16().collect();
        assert_eq!(version_string(&value).as_deref(), Some("Spotify"));
        assert_eq!(version_string(&[0, 65]), None);
        assert_eq!(version_string(&"  Example  ".encode_utf16().collect::<Vec<_>>()).as_deref(), Some("Example"));
    }

    #[test]
    #[ignore = "reads the installed Spotify executable"]
    fn installed_spotify_description_has_no_version_resource_suffix() {
        let path = std::path::PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA")).join(r"Spotify\Spotify.exe");
        assert_eq!(super::file_description(&path.to_string_lossy()).as_deref(), Some("Spotify"));
    }
}

/// Restores if minimized and brings the window to the front. Our process just
/// handled user input (click or hotkey), so the foreground lock allows this.
pub fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            SwitchToThisWindow(hwnd, true);
        }
    }
}

pub fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

pub fn exists(hwnd: HWND) -> bool {
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() }
}

pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd).as_bool() }
}

pub fn rect(hwnd: HWND) -> windows::Win32::Foundation::RECT {
    let mut rect = Default::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect) };
    rect
}

/// Visible frame bounds without the invisible resize border added to some
/// maximized windows.
pub fn visible_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
    };
    if result.is_ok() { rect } else { self::rect(hwnd) }
}

/// Moves a window whose visible frame intrudes into WDock's top-bar strip so
/// its top edge sits exactly below the bar. Keep the bottom edge on-screen.
pub fn move_below_topbar(hwnd: HWND, top: i32, monitor_bottom: i32) -> bool {
    // The work area already keeps maximized windows below the bar. A
    // maximized UWP frame (ApplicationFrameWindow) still reports its top
    // resize border in the DWM bounds, 8 px into the strip; the frame host
    // maximizes it straight back after every move, a burst of moves on each
    // activation that has left Settings minimized.
    if unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd).as_bool() } {
        return false;
    }
    let visible = visible_rect(hwnd);
    let offset = top - visible.top;
    if offset <= 0 { return false; }
    let window = rect(hwnd);
    let new_top = window.top + offset;
    let bottom = window.bottom.min(monitor_bottom);
    let height = bottom - new_top;
    if height < 100 { return false; }
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            window.left,
            new_top,
            window.right - window.left,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ).is_ok()
    }
}

/// The top-level window that takes the mouse at a screen point.
pub fn window_at(point: POINT) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) }
}

/// Whether any window, shown or not, sits above this one in the z-order.
pub fn has_window_above(hwnd: HWND) -> bool {
    unsafe { GetWindow(hwnd, GW_HWNDPREV) }.is_ok()
}

/// Covers its whole monitor without a caption: games and full-screen video.
pub fn is_fullscreen(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, WS_CAPTION};
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if !exists(hwnd) || !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd)
            || style & WS_CAPTION.0 == WS_CAPTION.0 || is_minimized(hwnd) {
            return false;
        }
        if !GetMonitorInfoW(monitor(hwnd), &mut info).as_bool() {
            return false;
        }
    }
    let r = rect(hwnd);
    let m = info.rcMonitor;
    let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
    // Maximized windows of apps that draw their own frame (Chromium,
    // Electron) have no caption and can cover the monitor while overhanging
    // it by their invisible borders; they are not full screen. A maximized
    // window that fits the monitor exactly is: Chromium keeps the maximized
    // state for full-screen video, and borderless games maximize themselves.
    let zoomed = unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd).as_bool() };
    covers && (!zoomed || r == m)
}

static GAME_RULES: std::sync::RwLock<Option<crate::model::config::GameModeConfig>> = std::sync::RwLock::new(None);

/// Per-app game mode overrides from the config.
pub fn set_game_rules(rules: &crate::model::config::GameModeConfig) {
    if let Ok(mut slot) = GAME_RULES.write() {
        *slot = (!rules.is_empty()).then(|| rules.clone());
    }
}

/// The user's override for this window's app, if any. Reads the process
/// name only when a list is configured.
fn game_rule(root: HWND, pid: u32) -> Option<bool> {
    let rules = GAME_RULES.read().ok()?;
    let rules = rules.as_ref()?;
    if !is_visible(root) || is_minimized(root) || is_cloaked(root) {
        return None;
    }
    rules.rule_for(&process_info(pid)?.exe)
}

/// The foreground app covers its monitor: a game or full-screen video, not
/// the desktop and not one of our own windows (the overview is full-screen too).
pub fn is_fullscreen_app(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let pid = process_id(root);
    if pid == unsafe { GetCurrentProcessId() } {
        return false;
    }
    if matches!(class_name(root).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
        return false;
    }
    if let Some(rule) = game_rule(root, pid) {
        return rule;
    }
    // Asking the shell goes through explorer, which can take a second while
    // a game loads; a captioned window is never the exclusive one.
    is_fullscreen(root) || (!has_caption(root) && exclusive_fullscreen())
}

fn has_caption(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, WS_CAPTION};
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    style & WS_CAPTION.0 == WS_CAPTION.0
}

/// A borderless, non-resizable window (how games present themselves, even
/// while they switch display modes), or any window while Windows reports a
/// Direct3D full-screen app. Such windows are never repositioned.
pub fn is_game_like(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, WS_CAPTION, WS_THICKFRAME};
    if hwnd.is_invalid() {
        return false;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    (style & WS_CAPTION.0 != WS_CAPTION.0 && style & WS_THICKFRAME.0 == 0)
        || exclusive_fullscreen()
        || game_rule(hwnd, process_id(hwnd)) == Some(true)
}

/// A Direct3D app holds exclusive full screen. Its window can briefly fail the
/// geometry check while the display mode switches, for example a game set to
/// a stretched 4:3 resolution, and showing a topmost window over it then makes
/// it drop out of full screen and minimize.
pub fn exclusive_fullscreen() -> bool {
    use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// Shows in its previous state (minimized stays minimized) without activating.
pub fn show(hwnd: HWND) {
    let _ = unsafe { ShowWindowAsync(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNA) };
}

/// Asks the window to close, as its title bar's close button would.
pub fn close(hwnd: HWND) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SC_CLOSE, WM_SYSCOMMAND};
    let _ = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
}

thread_local! {
    /// The last window wdock minimized itself (a dock click), for the log.
    static OWN_MINIMIZE: std::cell::Cell<Option<(HWND, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

pub fn minimize(hwnd: HWND) {
    OWN_MINIMIZE.set(Some((hwnd, std::time::Instant::now())));
    // Async so a hung target cannot freeze the shell.
    let _ = unsafe { ShowWindowAsync(hwnd, SW_MINIMIZE) };
}

/// Whether wdock itself asked `hwnd` to minimize within the last `within`.
pub fn minimized_by_wdock(hwnd: HWND, within: std::time::Duration) -> bool {
    OWN_MINIMIZE.get().is_some_and(|(h, at)| h == hwnd && at.elapsed() < within)
}

fn work_area(monitor: HMONITOR) -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(info.rcWork)
}

/// Where a window at `rect` lands when carried from the `from` work area to
/// `to`: same offset from the top-left corner, shrunk and pulled in to fit.
fn carry(rect: RECT, from: RECT, to: RECT) -> RECT {
    let width = (rect.right - rect.left).min(to.right - to.left);
    let height = (rect.bottom - rect.top).min(to.bottom - to.top);
    let left = (rect.left - from.left + to.left).clamp(to.left, to.right - width);
    let top = (rect.top - from.top + to.top).clamp(to.top, to.bottom - height);
    RECT { left, top, right: left + width, bottom: top + height }
}

/// Moves a window to another monitor, keeping it maximized if it was. Windows
/// sends per-monitor DPI-aware apps WM_DPICHANGED, so they rescale themselves.
/// Elevated windows refuse (UIPI); that is fine, they stay where they opened.
pub fn move_to_monitor(hwnd: HWND, target: HMONITOR) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, GetWindowRect, IsZoomed, SW_SHOWMAXIMIZED, SetWindowPlacement, WINDOWPLACEMENT,
    };
    let source = monitor(hwnd);
    if source == target || unsafe { IsIconic(hwnd) }.as_bool() {
        return false;
    }
    let (Some(from), Some(to)) = (work_area(source), work_area(target)) else { return false };
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            // The restored rectangle is in workspace coordinates, which differ
            // from screen ones by a constant, so carrying it is still exact.
            let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(hwnd, &mut placement).is_err() { return false; }
            placement.rcNormalPosition = carry(placement.rcNormalPosition, from, to);
            placement.showCmd = SW_SHOWMAXIMIZED.0 as u32;
            return SetWindowPlacement(hwnd, &placement).is_ok();
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() { return false; }
        let r = carry(rect, from, to);
        SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE).is_ok()
    }
}

#[cfg(test)]
mod carry_tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT { RECT { left, top, right, bottom } }

    #[test]
    fn keeps_offset_and_fits_the_target() {
        let from = rect(0, 30, 1920, 1080);
        let to = rect(1920, 30, 3200, 1024);
        assert_eq!(carry(rect(100, 130, 900, 730), from, to), rect(2020, 130, 2820, 730));
        // Too far right and too tall for the smaller monitor.
        assert_eq!(carry(rect(1500, 30, 1900, 1080), from, to), rect(2800, 30, 3200, 1024));
    }
}
