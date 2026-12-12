//! Name and icon lookups for newly seen apps, off the UI thread. Asking the
//! shell for an app's icon the first time can take hundreds of milliseconds
//! (namespace DLLs load, the icon is extracted), and on the UI thread that
//! delayed every click meanwhile, tray right-clicks included. The dock shows
//! the app at once with its file name and gets the icon when this answers.

use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;

use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
};

use crate::model::apps::{AppInfo, Identity};
use crate::services::icon_cache;

/// What the worker found, in a form that crosses threads: the bitmap
/// itself is a COM object of the worker's apartment, so pixels travel.
pub struct Found {
    pub identity: Identity,
    pub icon_px: u32,
    pub name: String,
    pub launch: String,
    pub pixels: Option<(u32, u32, Vec<u8>)>,
}

type Queue = Mutex<Sender<(Identity, u32)>>;

static QUEUE: OnceLock<Option<Queue>> = OnceLock::new();
static DONE: Mutex<Vec<Found>> = Mutex::new(Vec::new());

/// Queues a lookup. False when the worker could not start, so the caller
/// looks the app up itself.
pub fn request(identity: Identity, icon_px: u32) -> bool {
    let Some(queue) = QUEUE.get_or_init(start) else {
        return false;
    };
    queue.lock().is_ok_and(|tx| tx.send((identity, icon_px)).is_ok())
}

/// Answers since the last call, for `WM_APP_LOOKUP`.
pub fn take() -> Vec<Found> {
    DONE.lock().map(|mut done| std::mem::take(&mut *done)).unwrap_or_default()
}

fn start() -> Option<Queue> {
    let (tx, rx) = mpsc::channel::<(Identity, u32)>();
    let spawned = thread::Builder::new().name("app-lookup".into()).spawn(move || {
        // Shell icon extraction expects a single-threaded apartment.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let wic: Option<IWICImagingFactory> =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .inspect_err(|err| log::error!("app lookup: WIC unavailable: {err}"))
                .ok();
        // Idle, the thread sits in `recv`: no timer, no CPU.
        for (identity, icon_px) in rx {
            let started = std::time::Instant::now();
            let info = AppInfo::resolve(wic.as_ref(), &identity, icon_px, 0);
            if started.elapsed() > std::time::Duration::from_millis(250) {
                log::info!("looked up the name and icon of {} in {:?} (off the UI thread)", identity.exe, started.elapsed());
            }
            let pixels = info.icon.as_ref().and_then(icon_cache::read_pixels);
            let found = Found { identity, icon_px, name: info.name, launch: info.launch, pixels };
            if let Ok(mut done) = DONE.lock() {
                done.push(found);
            }
            crate::app::notify_app_lookup();
        }
    });
    match spawned {
        Ok(_) => Some(Mutex::new(tx)),
        Err(err) => {
            log::error!("app lookup thread: {err}");
            None
        }
    }
}
