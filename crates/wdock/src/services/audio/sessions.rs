//! Per-app volume on the default output, through the documented Core Audio
//! session API. Everything lives only while a `Sessions` does: one worker
//! thread owns the COM objects and sleeps until there is work, the callbacks
//! only leave a note for it, and the panel reads the last snapshot.
//!
//! Microsoft forbids blocking, (un)registering or releasing the last
//! reference to an audio object inside these callbacks, which is why they do
//! nothing but queue.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use windows::Win32::Foundation::{HWND, S_OK};
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateExpired, IAudioSessionControl,
    IAudioSessionControl2, IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDeviceEnumerator, ISimpleAudioVolume,
    MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, COINIT_MULTITHREADED,
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{BOOL, GUID, Interface, PCWSTR, PWSTR, Ref, Result, implement};

use crate::model::apps::{AppInfo, AppKey, Identity};
use crate::platform::wininfo;
use crate::services::icon_cache;
use crate::ui::bar;

/// Marks wdock's own changes, so their callbacks do not cause a second read.
const OWN_CHANGE: GUID = GUID::from_u128(0x5d0c1f0e_8a3b_4c0e_9c55_77d0a6b1e2f4);
const SYSTEM_KEY: &str = "system";

/// Premultiplied BGRA, ready for Direct2D.
#[derive(Debug, PartialEq, Eq)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// One row: every session of an app, or the system sounds.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub key: String,
    pub name: String,
    pub system: bool,
    /// 0.0 ..= 1.0, relative to the device volume.
    pub level: f32,
    pub muted: bool,
    pub icon: Option<Arc<Icon>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Loading,
    Ready,
    /// No default output, or Windows refused; the panel hides the section.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub state: State,
    pub apps: Vec<App>,
}

/// Merges the sessions of each app. An app counts as muted only when all its
/// sessions are; its level is the loudest one that can be heard. System
/// sounds come first, then apps by name.
fn group(sessions: impl IntoIterator<Item = App>) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for session in sessions {
        let Some(app) = apps.iter_mut().find(|a| a.key == session.key) else {
            apps.push(session);
            continue;
        };
        app.level = match (app.muted, session.muted) {
            (true, false) => session.level,
            (false, true) => app.level,
            _ => app.level.max(session.level),
        };
        app.muted &= session.muted;
    }
    apps.sort_by_cached_key(|a| (!a.system, a.name.to_lowercase(), a.key.clone()));
    apps
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Change {
    level: Option<f32>,
    muted: Option<bool>,
}

/// COM pointer on its way from a callback to the worker.
struct Handoff(IAudioSessionControl);
// SAFETY: Core Audio calls back on multithreaded-apartment threads and the
// worker is in that apartment too, so the pointer never changes apartment.
unsafe impl Send for Handoff {}

struct Details {
    key: String,
    name: String,
    icon: Option<Arc<Icon>>,
}

/// What the worker has to do. Repeated events collapse into one flag and
/// slider moves into the latest value, so a burst costs one pass.
#[derive(Default)]
struct Inbox {
    stop: bool,
    rebind: bool,
    refresh: bool,
    /// New sessions, with the binding that announced them.
    created: Vec<(u32, Handoff)>,
    changes: HashMap<String, Change>,
    details: Vec<Details>,
}

impl Inbox {
    fn is_empty(&self) -> bool {
        !(self.stop || self.rebind || self.refresh)
            && self.created.is_empty()
            && self.changes.is_empty()
            && self.details.is_empty()
    }
}

struct Shared {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    snapshot: Mutex<Snapshot>,
    target: isize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn new(target: HWND) -> Arc<Self> {
        Arc::new(Self {
            inbox: Mutex::new(Inbox { rebind: true, ..Default::default() }),
            wake: Condvar::new(),
            snapshot: Mutex::default(),
            target: target.0 as isize,
        })
    }

    /// Never held across a COM call, so callbacks do not wait here.
    fn post(&self, note: impl FnOnce(&mut Inbox)) {
        let mut inbox = lock(&self.inbox);
        if !inbox.stop {
            note(&mut inbox);
            drop(inbox);
            self.wake.notify_one();
        }
    }

    /// Sleeps until something is queued. `stop` stays set.
    fn next(&self) -> Inbox {
        let mut inbox = lock(&self.inbox);
        while inbox.is_empty() {
            inbox = self.wake.wait(inbox).unwrap_or_else(PoisonError::into_inner);
        }
        let stop = inbox.stop;
        std::mem::replace(&mut inbox, Inbox { stop, ..Default::default() })
    }

    fn stopped(&self) -> bool {
        lock(&self.inbox).stop
    }

    /// `force` tells the panel even without a difference: it already shows
    /// the value it asked for, which Windows may have refused.
    fn publish(&self, snapshot: Snapshot, force: bool) {
        let changed = {
            let mut last = lock(&self.snapshot);
            let changed = *last != snapshot;
            *last = snapshot;
            changed
        };
        if (changed || force) && !self.stopped() {
            bar::notify_model_changed(HWND(self.target as *mut _));
        }
    }
}

/// Live list of the apps on the default output. Dropping it unregisters
/// everything on the worker, without waiting for it.
pub struct Sessions {
    shared: Arc<Shared>,
}

impl Sessions {
    /// Changes are announced to `target` with `bar::notify_model_changed`.
    pub fn open(target: HWND, icon_px: u32) -> Self {
        let shared = Shared::new(target);
        let worker = shared.clone();
        let spawned = std::thread::Builder::new().name("app-volume".into()).spawn(move || {
            if with_com(COINIT_MULTITHREADED, || Worker::new(worker.clone(), icon_px).run()).is_none() {
                worker.publish(Snapshot { state: State::Unavailable, apps: Vec::new() }, false);
            }
        });
        if let Err(err) = spawned {
            log::warn!("app volume thread: {err}");
            shared.publish(Snapshot { state: State::Unavailable, apps: Vec::new() }, false);
        }
        Self { shared }
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.shared.snapshot).clone()
    }

    /// Also unmutes, like the main volume slider.
    pub fn set_level(&self, key: &str, level: f32) {
        self.shared.post(|inbox| {
            let change = inbox.changes.entry(key.to_owned()).or_default();
            change.level = Some(level.clamp(0.0, 1.0));
            if level > 0.0 {
                change.muted = Some(false);
            }
        });
    }

    pub fn set_muted(&self, key: &str, muted: bool) {
        self.shared.post(|inbox| inbox.changes.entry(key.to_owned()).or_default().muted = Some(muted));
    }

    /// The default output moved or came back: list the sessions of the new one.
    pub fn rebind(&self) {
        self.shared.post(|inbox| inbox.rebind = true);
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        self.shared.post(|inbox| inbox.stop = true);
    }
}

fn with_com<R>(model: COINIT, work: impl FnOnce() -> R) -> Option<R> {
    if let Err(err) = unsafe { CoInitializeEx(None, model) }.ok() {
        log::warn!("app volume COM: {err}");
        return None;
    }
    let result = work();
    unsafe { CoUninitialize() };
    Some(result)
}

#[implement(IAudioSessionEvents)]
struct SessionEvents(Arc<Shared>);

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(&self, _name: &PCWSTR, _context: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _path: &PCWSTR, _context: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _level: f32, _muted: BOOL, context: *const GUID) -> Result<()> {
        if unsafe { context.as_ref() } != Some(&OWN_CHANGE) {
            self.0.post(|inbox| inbox.refresh = true);
        }
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _count: u32, _levels: *const f32, _changed: u32, _context: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _group: *const GUID, _context: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        if state == AudioSessionStateExpired {
            self.0.post(|inbox| inbox.refresh = true);
        }
        Ok(())
    }
    /// The device went away, changed format or the audio service stopped:
    /// the session manager may be dead as well, so start over.
    fn OnSessionDisconnected(&self, _reason: AudioSessionDisconnectReason) -> Result<()> {
        self.0.post(|inbox| inbox.rebind = true);
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct NewSession {
    shared: Arc<Shared>,
    binding: u32,
}

impl IAudioSessionNotification_Impl for NewSession_Impl {
    fn OnSessionCreated(&self, session: Ref<IAudioSessionControl>) -> Result<()> {
        if let Some(session) = session.cloned() {
            self.shared.post(|inbox| inbox.created.push((self.binding, Handoff(session))));
        }
        Ok(())
    }
}

/// Reads and frees a string the audio service allocated.
fn take_string(text: Result<PWSTR>) -> Option<String> {
    let text = text.ok().filter(|t| !t.is_null())?;
    let value = unsafe { text.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    value.filter(|v| !v.is_empty())
}

struct Session {
    instance: String,
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    events: IAudioSessionEvents,
    key: String,
    level: f32,
    muted: bool,
}

impl Session {
    /// False when the session ended.
    fn read(&mut self) -> bool {
        unsafe {
            if !self.control.GetState().is_ok_and(|s| s != AudioSessionStateExpired) {
                return false;
            }
            let (Ok(level), Ok(muted)) = (self.volume.GetMasterVolume(), self.volume.GetMute()) else {
                return false;
            };
            (self.level, self.muted) = (level.clamp(0.0, 1.0), muted.as_bool());
        }
        true
    }

    fn apply(&self, change: Change) {
        let result = unsafe {
            change
                .level
                .map_or(Ok(()), |level| self.volume.SetMasterVolume(level, &OWN_CHANGE))
                .and_then(|()| change.muted.map_or(Ok(()), |muted| self.volume.SetMute(muted, &OWN_CHANGE)))
        };
        if let Err(err) = result {
            log::warn!("app volume: cannot change {}: {err}", self.key);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { self.control.UnregisterAudioSessionNotification(&self.events) };
    }
}

/// The sessions of one output device.
struct Binding {
    id: u32,
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    sessions: Vec<Session>,
}

impl Drop for Binding {
    fn drop(&mut self) {
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.created) };
    }
}

struct Known {
    name: String,
    system: bool,
    icon: Option<Arc<Icon>>,
}

struct Worker {
    shared: Arc<Shared>,
    icon_px: u32,
    binding: Option<Binding>,
    bindings: u32,
    /// Names and icons by app key; they outlive a device change.
    known: HashMap<String, Known>,
    wic: Option<IWICImagingFactory>,
    lookup: Option<mpsc::Sender<(String, Identity)>>,
}

impl Worker {
    fn new(shared: Arc<Shared>, icon_px: u32) -> Self {
        let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .inspect_err(|err| log::warn!("app volume: no icons: {err}"))
            .ok();
        Self { shared, icon_px, binding: None, bindings: 0, known: HashMap::new(), wic, lookup: None }
    }

    fn run(mut self) {
        loop {
            let inbox = self.shared.next();
            if inbox.stop {
                return;
            }
            let force = !inbox.changes.is_empty();
            for details in inbox.details {
                if let Some(known) = self.known.get_mut(&details.key) {
                    (known.name, known.icon) = (details.name, details.icon);
                }
            }
            if inbox.rebind {
                // Unregister from the old device before listening to the new one.
                self.binding = None;
                self.bind();
            }
            for (binding, Handoff(control)) in inbox.created {
                if self.binding.as_ref().is_some_and(|b| b.id == binding) {
                    self.add(control);
                }
            }
            if let Some(binding) = &mut self.binding {
                for (key, change) in inbox.changes {
                    binding.sessions.iter().filter(|s| s.key == key).for_each(|s| s.apply(change));
                }
                binding.sessions.retain_mut(Session::read);
            }
            self.shared.publish(self.snapshot(), force);
        }
    }

    fn bind(&mut self) {
        self.bindings = self.bindings.wrapping_add(1);
        match self.listen(self.bindings) {
            Ok(found) => found.into_iter().for_each(|control| self.add(control)),
            Err(err) => log::warn!("app volume unavailable: {err}"),
        }
    }

    fn listen(&mut self, id: u32) -> Result<Vec<IAudioSessionControl>> {
        unsafe {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let created: IAudioSessionNotification = NewSession { shared: self.shared.clone(), binding: id }.into();
            // Register before listing, so no session falls in between; one
            // seen twice is dropped in `describe`. Counting the list is also
            // what makes Windows start sending the notifications.
            manager.RegisterSessionNotification(&created)?;
            let binding = Binding { id, manager, created, sessions: Vec::new() };
            let list = binding.manager.GetSessionEnumerator()?;
            let found = (0..list.GetCount()?).filter_map(|i| list.GetSession(i).ok()).collect();
            self.binding = Some(binding);
            Ok(found)
        }
    }

    fn add(&mut self, control: IAudioSessionControl) {
        match self.describe(&control) {
            Ok(Some(session)) => {
                if let Some(binding) = &mut self.binding {
                    binding.sessions.push(session);
                }
            }
            Ok(None) => {}
            Err(err) => log::info!("app volume: skipping a session: {err}"),
        }
    }

    /// `None` for a session that is already listed or has ended.
    fn describe(&mut self, control: &IAudioSessionControl) -> Result<Option<Session>> {
        let control: IAudioSessionControl2 = control.cast()?;
        let volume: ISimpleAudioVolume = control.cast()?;
        let instance = take_string(unsafe { control.GetSessionInstanceIdentifier() }).unwrap_or_default();
        let listed = !instance.is_empty()
            && self.binding.as_ref().is_some_and(|b| b.sessions.iter().any(|s| s.instance == instance));
        if listed || unsafe { control.GetState()? } == AudioSessionStateExpired {
            return Ok(None);
        }
        // S_FALSE, a success code, means it is not.
        let system = unsafe { control.IsSystemSoundsSession() } == S_OK;
        let key = if system {
            self.known.entry(SYSTEM_KEY.to_owned()).or_insert_with(|| Known {
                name: "System sounds".into(),
                system,
                icon: None,
            });
            SYSTEM_KEY.to_owned()
        } else {
            self.identify(&control)?
        };
        let events: IAudioSessionEvents = SessionEvents(self.shared.clone()).into();
        unsafe { control.RegisterAudioSessionNotification(&events)? };
        Ok(Some(Session { instance, control, volume, events, key, level: 0.0, muted: false }))
    }

    /// The app key of a session, noting the app's name and icon on first sight.
    fn identify(&mut self, control: &IAudioSessionControl2) -> Result<String> {
        let pid = wininfo::app_process(unsafe { control.GetProcessId()? });
        let Some(process) = wininfo::process_info(pid) else {
            let key = format!("pid:{pid}");
            self.known.entry(key.clone()).or_insert_with(|| {
                let name = take_string(unsafe { control.GetDisplayName() }).filter(|n| !n.starts_with('@'));
                Known { name: name.unwrap_or_else(|| format!("Process {pid}")), system: false, icon: None }
            });
            return Ok(key);
        };
        let identity = Identity {
            aumid: process.package_aumid.map(|a| a.to_lowercase()),
            exe: process.exe.to_lowercase(),
        };
        let key = match identity.key() {
            AppKey::Aumid(id) => format!("aumid:{id}"),
            AppKey::Exe(path) => path,
        };
        if !self.known.contains_key(&key) {
            let cached = self.wic.as_ref().and_then(|wic| AppInfo::cached(wic, &identity, self.icon_px, 0));
            let known = match cached {
                Some(info) => Known { icon: icon(&info), name: info.name, system: false },
                None => {
                    let name = AppInfo::placeholder(&identity, 0).name;
                    self.look_up(key.clone(), identity);
                    Known { name, system: false, icon: None }
                }
            };
            self.known.insert(key.clone(), known);
        }
        Ok(key)
    }

    /// Asks the shell on a second thread: extracting an icon can take
    /// hundreds of milliseconds and needs a single-threaded apartment. The
    /// thread starts on the first cache miss and ends with the worker.
    fn look_up(&mut self, key: String, identity: Identity) {
        let (shared, icon_px) = (&self.shared, self.icon_px);
        let lookup = self.lookup.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<(String, Identity)>();
            let shared = shared.clone();
            let work = move || {
                let wic: Option<IWICImagingFactory> =
                    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();
                for (key, identity) in rx {
                    if shared.stopped() {
                        break;
                    }
                    let info = AppInfo::resolve(wic.as_ref(), &identity, icon_px, 0);
                    let details = Details { key, icon: icon(&info), name: info.name };
                    shared.post(|inbox| inbox.details.push(details));
                }
            };
            let spawned = std::thread::Builder::new()
                .name("app-volume-icons".into())
                .spawn(move || with_com(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE, work));
            if let Err(err) = spawned {
                log::warn!("app volume icons: {err}");
            }
            tx
        });
        let _ = lookup.send((key, identity));
    }

    fn snapshot(&self) -> Snapshot {
        let Some(binding) = &self.binding else {
            return Snapshot { state: State::Unavailable, apps: Vec::new() };
        };
        let apps = group(binding.sessions.iter().filter_map(|session| {
            let known = self.known.get(&session.key)?;
            Some(App {
                key: session.key.clone(),
                name: known.name.clone(),
                system: known.system,
                level: session.level,
                muted: session.muted,
                icon: known.icon.clone(),
            })
        }));
        Snapshot { state: State::Ready, apps }
    }
}

fn icon(info: &AppInfo) -> Option<Arc<Icon>> {
    let (width, height, pixels) = icon_cache::read_pixels(info.icon.as_ref()?)?;
    Some(Arc::new(Icon { width, height, pixels }))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Win32::Media::Audio::{AUDCLNT_SHAREMODE_SHARED, IAudioClient};

    use super::*;

    fn session(key: &str, name: &str, level: f32, muted: bool) -> App {
        App { key: key.into(), name: name.into(), system: key == SYSTEM_KEY, level, muted, icon: None }
    }

    #[test]
    fn sessions_of_one_app_become_one_row() {
        let apps = group([
            session("b", "zebra", 0.2, false),
            session("a", "Browser", 0.4, false),
            session(SYSTEM_KEY, "System sounds", 1.0, false),
            session("a", "Browser", 0.9, false),
        ]);
        let rows: Vec<_> = apps.iter().map(|a| (a.key.as_str(), a.level)).collect();
        assert_eq!(rows, [(SYSTEM_KEY, 1.0), ("a", 0.9), ("b", 0.2)]);
        assert!(group([]).is_empty());
    }

    #[test]
    fn same_name_does_not_merge_different_apps() {
        assert_eq!(group([session("a", "Player", 1.0, false), session("b", "Player", 1.0, false)]).len(), 2);
    }

    #[test]
    fn an_app_is_muted_only_when_every_session_is() {
        for order in [[(0.9, true), (0.3, false)], [(0.3, false), (0.9, true)]] {
            let app = &group(order.map(|(level, muted)| session("a", "A", level, muted)))[0];
            // The muted session cannot be heard, so its level does not count.
            assert_eq!((app.level, app.muted), (0.3, false));
        }
        let app = &group([session("a", "A", 0.9, true), session("a", "A", 0.3, true)])[0];
        assert_eq!((app.level, app.muted), (0.9, true));
    }

    #[test]
    fn requests_collapse_until_the_worker_reads_them() {
        let sessions = Sessions { shared: Shared::new(HWND::default()) };
        assert!(sessions.shared.next().rebind);
        assert!(lock(&sessions.shared.inbox).is_empty());
        for level in [0.1, 0.5, 1.7] {
            sessions.set_level("a", level);
        }
        sessions.set_muted("b", true);
        sessions.set_level("c", 0.0);
        let inbox = sessions.shared.next();
        assert_eq!(inbox.changes["a"], Change { level: Some(1.0), muted: Some(false) });
        assert_eq!(inbox.changes["b"], Change { level: None, muted: Some(true) });
        assert_eq!(inbox.changes["c"], Change { level: Some(0.0), muted: None });
        assert!(!inbox.stop && !inbox.rebind);
    }

    #[test]
    fn nothing_is_queued_after_closing() {
        let sessions = Sessions { shared: Shared::new(HWND::default()) };
        let shared = sessions.shared.clone();
        shared.next();
        drop(sessions);
        shared.post(|inbox| inbox.refresh = true);
        let inbox = shared.next();
        assert!(inbox.stop && !inbox.refresh);
    }

    fn wait(sessions: &Sessions, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let started = Instant::now();
        loop {
            let snapshot = sessions.snapshot();
            if done(&snapshot) || started.elapsed() > Duration::from_secs(10) {
                return snapshot;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Reads only. Passes without an output device, where the list is unavailable.
    #[test]
    fn live_list_has_one_row_per_app_and_the_worker_ends() {
        let sessions = Sessions::open(HWND::default(), 32);
        let snapshot = wait(&sessions, |s| s.state != State::Loading);
        assert_ne!(snapshot.state, State::Loading);
        for app in &snapshot.apps {
            eprintln!("{} level={:.2} muted={} icon={}", app.name, app.level, app.muted, app.icon.is_some());
            assert!(!app.name.is_empty());
            assert_eq!(snapshot.apps.iter().filter(|a| a.key == app.key).count(), 1);
        }
        let shared = Arc::downgrade(&sessions.shared);
        drop(sessions);
        let started = Instant::now();
        // The callbacks hold the shared state, so this also proves they were unregistered.
        while shared.strong_count() > 0 && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(shared.strong_count(), 0);
    }

    /// Opens real sessions of the test process (no sound is played) and
    /// changes only those.
    #[test]
    #[ignore = "needs an output device; opens audio sessions for the test program"]
    fn live_session_appears_and_follows_changes() {
        with_com(COINIT_MULTITHREADED, || unsafe {
            let open = |id: u128| {
                let guid = GUID::from_u128(id);
                let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
                let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
                let mix = client.GetMixFormat().unwrap();
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, mix, Some(&guid)).unwrap();
                CoTaskMemFree(Some(mix.cast()));
                let volume: ISimpleAudioVolume = client.GetService().unwrap();
                (client, volume)
            };
            let exe = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
            let row = |s: &Snapshot| s.apps.iter().find(|a| a.key == exe).cloned();

            let sessions = Sessions::open(HWND::default(), 32);
            assert_eq!(wait(&sessions, |s| s.state != State::Loading).state, State::Ready);
            assert!(row(&sessions.snapshot()).is_none());

            let first = open(0x6f0d2b1c_1111_4a4a_8a8a_000000000001);
            let second = open(0x6f0d2b1c_1111_4a4a_8a8a_000000000002);
            assert!(row(&wait(&sessions, |s| row(s).is_some())).is_some(), "a new session was not listed");
            // The second one is announced separately; give it time to be listed too.
            std::thread::sleep(Duration::from_millis(500));

            // From wdock, on both sessions.
            let both = |level: f32| [&first, &second].iter().all(|(_, v)| (v.GetMasterVolume().unwrap() - level).abs() < 0.01);
            sessions.set_level(&exe, 0.25);
            wait(&sessions, |_| both(0.25));
            assert!(both(0.25));
            sessions.set_muted(&exe, true);
            assert!(row(&wait(&sessions, |s| row(s).is_some_and(|a| a.muted))).unwrap().muted);
            assert!(first.1.GetMute().unwrap().as_bool() && second.1.GetMute().unwrap().as_bool());

            // From elsewhere.
            first.1.SetMute(false, std::ptr::null()).unwrap();
            first.1.SetMasterVolume(0.6, std::ptr::null()).unwrap();
            let changed = |a: &App| !a.muted && (a.level - 0.6).abs() < 0.01;
            let seen = row(&wait(&sessions, |s| row(s).is_some_and(|a| changed(&a)))).unwrap();
            assert!(changed(&seen), "{seen:?}");

            sessions.rebind();
            std::thread::sleep(Duration::from_millis(500));
            assert!(row(&sessions.snapshot()).is_some_and(|a| changed(&a)), "lost after a rebind");

            // Windows keeps the volume of a session id, so leave it as it was.
            for (_, volume) in [&first, &second] {
                volume.SetMasterVolume(1.0, std::ptr::null()).unwrap();
                volume.SetMute(false, std::ptr::null()).unwrap();
            }
        })
        .unwrap();
    }

    /// In a process of its own: Windows does not report the end of a session
    /// to the process that opened it.
    #[test]
    #[ignore = "needs an output device; PowerShell plays a second of silence"]
    fn live_app_leaves_the_list_when_it_quits() {
        let wav = std::env::temp_dir().join(format!("wdock-silence-{}.wav", std::process::id()));
        let data = vec![0u8; 48_000 * 4];
        let mut file = b"RIFF".to_vec();
        file.extend((36 + data.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        file.extend(48_000u32.to_le_bytes());
        file.extend((48_000u32 * 4).to_le_bytes());
        file.extend(b"\x04\0\x10\0data");
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        std::fs::write(&wav, file).unwrap();

        let sessions = Sessions::open(HWND::default(), 32);
        assert_eq!(wait(&sessions, |s| s.state != State::Loading).state, State::Ready);
        let play = format!("(New-Object Media.SoundPlayer '{}').PlaySync()", wav.display());
        let mut player = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &play]).spawn().unwrap();
        let key = wininfo::process_info(player.id()).unwrap().exe.to_lowercase();
        let listed = |s: &Snapshot| s.apps.iter().any(|a| a.key == key);
        let appeared = listed(&wait(&sessions, listed));
        player.wait().unwrap();
        let left = !listed(&wait(&sessions, |s| !listed(s)));
        let _ = std::fs::remove_file(&wav);
        assert!(appeared && left, "appeared {appeared}, left {left}");
    }
}
