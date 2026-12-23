use std::thread;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IDispatch, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    CSIDL_DESKTOP, IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SEE_MASK_NOASYNC,
    SHELLEXECUTEINFOW, SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellExecuteExW,
    ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{BSTR, Interface, PCWSTR, Result, w};

use super::app_versions;

/// Opens a path, URI or `shell:AppsFolder\<AUMID>` without blocking the UI thread.
pub fn open(target: &str) {
    launch(target, false);
}

/// Windows can elevate executable and shortcut targets through the normal UAC prompt.
pub fn supports_elevation(target: &str) -> bool {
    std::path::Path::new(target).extension().and_then(|value| value.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk"))
        || app_versions::is_squirrel_target(target)
}

pub fn open_as_admin(target: &str) {
    launch(target, true);
}

/// Runs `program` with `parameters`, as Win+R does.
pub fn run(program: &str, parameters: &str) {
    launch_with(program, parameters, false);
}

fn launch(target: &str, elevate: bool) {
    launch_with(target, "", elevate);
}

fn launch_with(target: &str, parameters: &str, elevate: bool) {
    let target = target.to_owned();
    let parameters = parameters.to_owned();
    let spawned = thread::Builder::new().name("launch".into()).spawn(move || {
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok() };
        let target = current(target, elevate);
        let launched = in_explorer(&target, &parameters, elevate).or_else(|err| {
            log::warn!("explorer could not open {target}, launching directly: {err}");
            directly(&target, &parameters, elevate)
        });
        match launched {
            Ok(()) => log::info!("launched {target}"),
            Err(err) => log::warn!("failed to launch {target}: {err}"),
        }
        if initialized { unsafe { CoUninitialize() }; }
    });
    if let Err(err) = spawned {
        log::error!("could not spawn launch thread: {err}");
    }
}

/// Where `target` is now: an app that updated itself while wdock runs has
/// left the path it was pinned with. Elevation needs the program itself.
fn current(target: String, elevate: bool) -> String {
    let program = (elevate && app_versions::is_squirrel_target(&target)).then(|| app_versions::program_of(&target)).flatten();
    program.or_else(|| app_versions::Finder::new().relocate(&target)).unwrap_or(target)
}

/// Runs the target inside explorer. A direct ShellExecute makes every app a
/// child of wdock, and Task Manager then adds a game's memory, CPU and disk to
/// wdock's row. A failure inside explorer surfaces as its own dialog, not here.
fn in_explorer(target: &str, parameters: &str, elevate: bool) -> Result<()> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let (location, root) = (VARIANT::from(CSIDL_DESKTOP as i32), VARIANT::default());
        let mut desktop_window = 0;
        let desktop = windows.FindWindowSW(&location, &root, SWC_DESKTOP, &mut desktop_window, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let view: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        // The click gave wdock the foreground right; explorer needs it for the new window.
        let _ = AllowSetForegroundWindow(super::wininfo::process_id(HWND(desktop_window as isize as _)));
        let optional = |value: &str| if value.is_empty() { VARIANT::default() } else { VARIANT::from(BSTR::from(value)) };
        shell.ShellExecute(
            &BSTR::from(target),
            &optional(parameters),
            &VARIANT::default(),
            &optional(if elevate { "runas" } else { "" }),
            &VARIANT::from(SW_SHOWNORMAL.0),
        )
    }
}

fn directly(target: &str, parameters: &str, elevate: bool) -> Result<()> {
    let file: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let params: Vec<u16> = parameters.encode_utf16().chain([0]).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: if elevate { w!("runas") } else { PCWSTR::null() },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if parameters.is_empty() { PCWSTR::null() } else { PCWSTR(params.as_ptr()) },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

/// Runs a PowerShell script elevated (UAC prompt) in a console that stays open
/// so its result can be read. The script travels in the command line rather
/// than a file, so nothing user-writable is executed with admin rights.
pub fn powershell_elevated(script: &str, arguments: &str) {
    let command = format!("& {{
{script}
}} {arguments}");
    let utf16: Vec<u8> = command.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let parameters = format!("-NoProfile -NoExit -ExecutionPolicy Bypass -EncodedCommand {}", base64(&utf16));
    let spawned = thread::Builder::new().name("elevate".into()).spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, file, params) = (wide("runas"), wide("powershell.exe"), wide(&parameters));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(err) = unsafe { ShellExecuteExW(&mut info) } {
            // Also reached when the UAC prompt is declined.
            log::warn!("elevated PowerShell did not start: {err}");
        }
    });
    if let Err(err) = spawned {
        log::error!("could not spawn elevation thread: {err}");
    }
}

/// Quotes a value as a PowerShell single-quoted string literal.
pub fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { TABLE[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_and_quoting_match_powershell() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(super::powershell_quote("It's"), "'It''s'");
    }

    #[test]
    fn elevation_option_is_limited_to_executables_and_shortcuts() {
        assert!(super::supports_elevation(r"C:\Apps\Editor.EXE"));
        assert!(super::supports_elevation(r"C:\Apps\Editor.lnk"));
        assert!(super::supports_elevation(r"shell:AppsFolder\com.squirrel.Example.Example"));
        assert!(!super::supports_elevation("ms-settings:"));
        assert!(!super::supports_elevation(r"shell:AppsFolder\Example.App!Main"));
    }

    #[test]
    #[ignore = "starts charmap through the running explorer"]
    fn explorer_opens_the_target() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        super::in_explorer("charmap.exe", "", false).unwrap();
    }
}
