//! The set of app windows, kept current from WinEvent notifications, and the
//! dock entries derived from it (pinned apps first, then other running apps).
//!
//! Workspaces are Windows' own virtual desktops: windows on other desktops are
//! cloaked by the shell and therefore not tracked here.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICBitmapSource, IWICImagingFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_DESTROY, EVENT_SYSTEM_FOREGROUND, EnumWindows, GetForegroundWindow,
};
use windows::core::BOOL;

use crate::model::apps::{AppInfo, AppKey, Identity, Pinned};
use crate::platform::{launch, wininfo};
use crate::services::{app_lookup, icon_cache};

pub struct TrackedWindow {
    pub hwnd: HWND,
    pub identity: Identity,
    pub monitor: HMONITOR,
    pub last_active: u64,
    pub flashing: bool,
    /// Unread count the app shows in its title, as in "(3) Inbox".
    pub badge: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntrySource {
    Pinned(usize),
    Running(AppKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub source: EntrySource,
    /// In creation order, which keeps click-to-cycle stable.
    pub windows: Vec<HWND>,
    /// Most recently activated window.
    pub recent: Option<HWND>,
    /// Owns the foreground window.
    pub active: bool,
    pub flashing: bool,
    /// The largest unread count among its windows.
    pub badge: Option<u32>,
}

impl Entry {
    pub fn is_pinned(&self) -> bool {
        matches!(self.source, EntrySource::Pinned(_))
    }
}

pub struct WindowModel {
    pinned: Vec<Pinned>,
    windows: Vec<TrackedWindow>,
    apps: HashMap<AppKey, AppInfo>,
    /// Apps shown with a placeholder while the lookup thread finds their icon.
    looking_up: HashSet<AppKey>,
    foreground: Option<HWND>,
    clock: u64,
    wic: Option<IWICImagingFactory>,
    icon_px: u32,
    /// The startup scan reads cached icons at once, so the first frame has them.
    scanning: bool,
    /// Bumped whenever the pinned list changes, since entries refer to it by index.
    pins_revision: u64,
    /// An app just opened from a per-monitor dock, whose window belongs there.
    placement: Option<Placement>,
}

/// Apps open where Windows or their saved state says, often the primary
/// monitor; a dock that shows only its monitor's windows would then never see
/// the app it opened. The first matching window is carried to the dock.
struct Placement {
    source: EntrySource,
    monitor: HMONITOR,
    until: Instant,
}

/// Long enough for a cold start of a heavy app.
const PLACEMENT_WINDOW: Duration = Duration::from_secs(20);
/// Starting to track one window normally takes well under a millisecond;
/// slower than this, the log names the step that stalled the UI thread.
const SLOW_TRACK: Duration = Duration::from_millis(50);

fn hidden_path() -> PathBuf {
    crate::paths::local_dir().join("hidden.txt")
}

/// Shows windows that versions before 0.4, which hid windows for their own
/// workspaces, left hidden after a crash or upgrade.
pub fn restore_orphans() {
    let path = hidden_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let mut restored = 0;
    for line in text.lines() {
        if let Ok(value) = line.trim().parse::<isize>() {
            let hwnd = HWND(value as *mut _);
            if wininfo::exists(hwnd) && !wininfo::is_visible(hwnd) {
                wininfo::show(hwnd);
                restored += 1;
            }
        }
    }
    let _ = fs::remove_file(&path);
    if restored > 0 {
        log::warn!("restored {restored} window(s) hidden by a previous run");
    }
}

impl WindowModel {
    pub fn new(pinned_targets: &[String], icon_px: u32) -> Self {
        let wic: Option<IWICImagingFactory> =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .inspect_err(|err| log::error!("WIC unavailable, icons disabled: {err}"))
                .ok();
        let pinned = match &wic {
            Some(wic) => pinned_targets.iter().filter_map(|t| Pinned::resolve(wic, t, icon_px)).collect(),
            None => Vec::new(),
        };
        let mut model = Self::empty(pinned);
        model.wic = wic;
        model.icon_px = icon_px;
        model
    }

    fn empty(pinned: Vec<Pinned>) -> Self {
        Self {
            pinned,
            windows: Vec::new(),
            apps: HashMap::new(),
            looking_up: HashSet::new(),
            foreground: None,
            clock: 0,
            wic: None,
            icon_px: 0,
            scanning: false,
            pins_revision: 0,
            placement: None,
        }
    }

    /// Reload icon sources only when their requested resolution changes.
    pub fn set_icon_size(&mut self, icon_px: u32) {
        if self.icon_px == icon_px { return; }
        self.icon_px = icon_px;
        let Some(wic) = self.wic.as_ref() else { return; };
        for pin in &mut self.pinned {
            if let Some(fresh) = Pinned::resolve(wic, &pin.target, icon_px)
                && fresh.icon.is_some() {
                    pin.icon = fresh.icon;
                }
        }
        for (key, app) in &mut self.apps {
            if let Some(window) = self.windows.iter().find(|w| w.identity.key() == *key) {
                let fresh = AppInfo::resolve(Some(wic), &window.identity, icon_px, app.first_seen);
                if fresh.icon.is_some() { app.icon = fresh.icon; }
            }
        }
    }

    /// Picks up windows that existed before the hooks were installed.
    pub fn scan(&mut self) {
        let mut found: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), windows::Win32::Foundation::LPARAM((&raw mut found) as isize));
        }
        // EnumWindows is top-to-bottom in z-order; insert bottom-up so the
        // topmost window ends up most recent.
        self.scanning = true;
        for hwnd in found.into_iter().rev() {
            if self.refresh(hwnd) {
                self.touch(hwnd);
            }
        }
        self.scanning = false;
        let foreground = unsafe { GetForegroundWindow() };
        self.set_foreground(foreground);
        log::info!("tracking {} window(s) in {} running app(s)", self.windows.len(), self.apps.len());
    }

    /// Applies queued WinEvents. Returns whether anything visible changed.
    pub fn apply(&mut self, events: Vec<(u32, HWND)>) -> bool {
        let mut changed = false;
        for (event, hwnd) in events {
            changed |= match event {
                EVENT_OBJECT_DESTROY => self.remove(hwnd),
                // Switching between known windows is a hot path (Alt+Tab can
                // deliver several foreground events per frame). Their app
                // identity and visibility are already cached, so don't repeat
                // the DWM/process/window queries in `refresh` for each step.
                EVENT_SYSTEM_FOREGROUND if self.index(hwnd).is_some() => self.set_foreground(hwnd),
                EVENT_SYSTEM_FOREGROUND => self.refresh(hwnd) | self.set_foreground(hwnd),
                _ => self.refresh(hwnd),
            };
        }
        changed | self.recover_foreground(|| unsafe { GetForegroundWindow() })
    }

    /// A window that takes the foreground and vanishes (a console flashing by)
    /// hands it back without Windows sending another foreground event, so once
    /// we have lost track, ask who is really in front.
    fn recover_foreground(&mut self, actual: impl FnOnce() -> HWND) -> bool {
        self.foreground.is_none() && self.set_foreground(actual())
    }

    pub fn set_flashing(&mut self, hwnd: HWND, flashing: bool) -> bool {
        let Some(window) = self.windows.iter_mut().find(|w| w.hwnd == hwnd) else {
            return false;
        };
        std::mem::replace(&mut window.flashing, flashing) != flashing
    }

    fn index(&self, hwnd: HWND) -> Option<usize> {
        self.windows.iter().position(|w| w.hwnd == hwnd)
    }

    /// Re-evaluates one window: starts or stops tracking it, or notes a monitor change.
    fn refresh(&mut self, hwnd: HWND) -> bool {
        let wanted = wininfo::is_app_window(hwnd);
        match (self.index(hwnd), wanted) {
            (Some(i), true) => {
                let monitor = wininfo::monitor(hwnd);
                let badge = badge_of(&wininfo::title(hwnd));
                let window = &mut self.windows[i];
                (std::mem::replace(&mut window.monitor, monitor) != monitor)
                    | (std::mem::replace(&mut window.badge, badge) != badge)
            }
            (Some(_), false) => self.remove(hwnd),
            (None, true) => {
                let started = Instant::now();
                let identity = Identity::of_window(hwnd);
                let identified = started.elapsed();
                log::debug!("track {:?} \"{}\" {:?}", hwnd.0, wininfo::title(hwnd), identity);
                let monitor = self.place(hwnd, &identity).unwrap_or_else(|| wininfo::monitor(hwnd));
                let badge = badge_of(&wininfo::title(hwnd));
                let placed = started.elapsed();
                let exe = identity.exe.clone();
                self.insert(TrackedWindow { hwnd, identity, monitor, last_active: 0, flashing: false, badge });
                let total = started.elapsed();
                if total > SLOW_TRACK {
                    log::warn!("tracking a new window of {exe} took {total:?} (identity {identified:?}, title and monitor {:?}, name and icon {:?})",
                        placed - identified, total - placed);
                }
                true
            }
            (None, false) => false,
        }
    }

    fn insert(&mut self, window: TrackedWindow) {
        let key = window.identity.key();
        let pinned = self.pinned.iter().any(|p| p.matches(&window.identity));
        if !pinned && !self.apps.contains_key(&key) {
            self.clock += 1;
            let info = self.app_info(&window.identity, self.clock);
            self.apps.insert(key, info);
        }
        self.windows.push(window);
    }

    /// A placeholder now and the real name and icon from the lookup thread:
    /// this runs on the UI thread, and a first-time shell lookup there delayed
    /// every click meanwhile. Reading the disk cache is left to that thread
    /// too, since an app's window appears while its start keeps the disk busy.
    fn app_info(&mut self, identity: &Identity, first_seen: u64) -> AppInfo {
        let Some(wic) = self.wic.as_ref() else {
            return AppInfo::placeholder(identity, first_seen);
        };
        if self.scanning
            && let Some(hit) = AppInfo::cached(wic, identity, self.icon_px, first_seen) {
                return hit;
            }
        let key = identity.key();
        // Also for a process we may not query ("hwnd:..."): the shell still
        // has a generic icon for it, but took up to 360 ms to say so.
        if self.looking_up.contains(&key) || app_lookup::request(identity.clone(), self.icon_px) {
            self.looking_up.insert(key);
            return AppInfo::placeholder(identity, first_seen);
        }
        // No lookup thread: a generic icon is not worth stalling for.
        if !AppInfo::can_look_up(identity) {
            return AppInfo::placeholder(identity, first_seen);
        }
        let started = std::time::Instant::now();
        let info = AppInfo::resolve(Some(wic), identity, self.icon_px, first_seen);
        if started.elapsed() > std::time::Duration::from_millis(100) {
            log::warn!("looking up the name and icon of {} took {:?}", identity.exe, started.elapsed());
        }
        info
    }

    /// Takes answers from the lookup thread. Returns whether a dock entry changed.
    pub fn apply_lookups(&mut self, found: Vec<app_lookup::Found>) -> bool {
        let mut changed = false;
        for found in found {
            let key = found.identity.key();
            self.looking_up.remove(&key);
            if found.icon_px != self.icon_px {
                // The icon size changed meanwhile; ask again at the new size.
                if self.apps.get(&key).is_some_and(|a| a.icon.is_none())
                    && app_lookup::request(found.identity, self.icon_px) {
                    self.looking_up.insert(key);
                }
                continue;
            }
            let Some(app) = self.apps.get_mut(&key) else {
                continue;
            };
            let icon = match (&self.wic, found.pixels) {
                (Some(wic), Some((width, height, pixels))) => icon_cache::bitmap(wic, width, height, &pixels),
                _ => None,
            };
            app.name = found.name;
            app.launch = found.launch;
            if icon.is_some() {
                app.icon = icon;
            }
            changed = true;
        }
        changed
    }

    fn remove(&mut self, hwnd: HWND) -> bool {
        let Some(i) = self.index(hwnd) else {
            return false;
        };
        let window = self.windows.remove(i);
        let key = window.identity.key();
        if !self.windows.iter().any(|w| w.identity.key() == key) {
            // Forget it so it reappears at the end next time, like macOS.
            self.apps.remove(&key);
        }
        if self.foreground == Some(hwnd) {
            self.foreground = None;
        }
        true
    }

    fn touch(&mut self, hwnd: HWND) {
        self.clock += 1;
        let clock = self.clock;
        if let Some(window) = self.windows.iter_mut().find(|w| w.hwnd == hwnd) {
            window.last_active = clock;
            window.flashing = false;
        }
    }

    /// Dialogs and other owned windows count as their main window's app.
    fn set_foreground(&mut self, hwnd: HWND) -> bool {
        let tracked = if self.index(hwnd).is_some() {
            Some(hwnd)
        } else {
            let owner = wininfo::root_owner(hwnd);
            self.index(owner).map(|_| owner)
        };
        let mut moved = false;
        if let Some(hwnd) = tracked {
            self.touch(hwnd);
            // A single-instance app answers a launch by bringing its window forward.
            if self.placement.is_some()
                && let Some(i) = self.index(hwnd)
                && let Some(monitor) = self.place(hwnd, &self.windows[i].identity.clone()) {
                    moved = std::mem::replace(&mut self.windows[i].monitor, monitor) != monitor;
            }
        }
        (std::mem::replace(&mut self.foreground, tracked) != tracked) | moved
    }

    /// Dock entries, optionally limited to windows on one monitor. Pinned apps
    /// are always present; other apps follow in the order they first appeared.
    pub fn entries(&self, monitor: Option<HMONITOR>) -> Vec<Entry> {
        let empty = |source| Entry { source, windows: Vec::new(), recent: None, active: false, flashing: false, badge: None };
        let mut pinned: Vec<Entry> = (0..self.pinned.len()).map(|i| empty(EntrySource::Pinned(i))).collect();
        let mut running: Vec<Entry> = Vec::new();

        let mut recency: HashMap<isize, u64> = HashMap::new();
        for window in &self.windows {
            if monitor.is_some_and(|m| m != window.monitor) {
                continue;
            }
            recency.insert(window.hwnd.0 as isize, window.last_active);
            let entry = match self.pinned.iter().position(|p| p.matches(&window.identity)) {
                Some(i) => &mut pinned[i],
                None => {
                    let key = window.identity.key();
                    let source = EntrySource::Running(key);
                    match running.iter().position(|e| e.source == source) {
                        Some(i) => &mut running[i],
                        None => {
                            running.push(empty(source));
                            running.last_mut().expect("just pushed")
                        }
                    }
                }
            };
            entry.windows.push(window.hwnd);
            entry.flashing |= window.flashing;
            entry.badge = entry.badge.max(window.badge);
            entry.active |= self.foreground == Some(window.hwnd);
        }

        running.sort_by_key(|e| match &e.source {
            EntrySource::Running(key) => self.apps.get(key).map_or(u64::MAX, |a| a.first_seen),
            EntrySource::Pinned(_) => 0,
        });
        pinned.extend(running);
        for entry in &mut pinned {
            entry.recent = entry.windows.iter().copied().max_by_key(|h| recency.get(&(h.0 as isize)).copied().unwrap_or(0));
        }
        pinned
    }

    pub fn entry_name(&self, entry: &Entry) -> &str {
        match &entry.source {
            EntrySource::Pinned(i) => &self.pinned[*i].name,
            EntrySource::Running(key) => self.apps.get(key).map_or("", |a| a.name.as_str()),
        }
    }

    /// Stable cache key plus the icon to draw.
    pub fn entry_icon(&self, entry: &Entry) -> Option<(String, &IWICBitmapSource)> {
        match &entry.source {
            EntrySource::Pinned(i) => self.pinned[*i].icon.as_ref().map(|icon| (format!("pin:{}", self.pinned[*i].target), icon)),
            EntrySource::Running(key) => {
                self.apps.get(key)?.icon.as_ref().map(|icon| (format!("app:{key:?}"), icon))
            }
        }
    }

    pub fn entry_launch(&self, entry: &Entry) -> Option<&str> {
        match &entry.source {
            EntrySource::Pinned(i) => Some(&self.pinned[*i].target),
            EntrySource::Running(key) => self.apps.get(key).map(|a| a.launch.as_str()),
        }
    }

    /// Name of the app owning the foreground window, for the top bar.
    pub fn foreground_name(&self) -> Option<&str> {
        let window = self.windows.iter().find(|w| Some(w.hwnd) == self.foreground)?;
        match self.pinned.iter().find(|p| p.matches(&window.identity)) {
            Some(pinned) => Some(&pinned.name),
            None => self.apps.get(&window.identity.key()).map(|a| a.name.as_str()),
        }
    }

    /// Re-reads every window's monitor. Monitor handles change when displays
    /// come and go, and Windows moves windows off a removed monitor without
    /// telling us, which would leave them on no dock.
    pub fn refresh_monitors(&mut self) -> bool {
        let mut changed = false;
        for window in &mut self.windows {
            let monitor = wininfo::monitor(window.hwnd);
            changed |= std::mem::replace(&mut window.monitor, monitor) != monitor;
        }
        changed
    }

    /// The next window of `entry`'s app that opens or comes forward soon
    /// belongs on `monitor`, the monitor of the dock it was opened from.
    pub fn place_next_window(&mut self, entry: &Entry, monitor: HMONITOR) {
        self.placement = Some(Placement { source: entry.source.clone(), monitor, until: Instant::now() + PLACEMENT_WINDOW });
    }

    /// Carries `hwnd` to the pending placement's monitor when it is that app's
    /// window, ending the placement. Returns the window's monitor if it moved.
    fn place(&mut self, hwnd: HWND, identity: &Identity) -> Option<HMONITOR> {
        let placement = self.placement.as_ref()?;
        if Instant::now() > placement.until {
            self.placement = None;
            return None;
        }
        let matches = match &placement.source {
            EntrySource::Pinned(i) => self.pinned.get(*i).is_some_and(|p| p.matches(identity)),
            EntrySource::Running(key) => identity.key() == *key,
        };
        if !matches {
            return None;
        }
        let target = self.placement.take()?.monitor;
        if wininfo::monitor(hwnd) == target || !wininfo::move_to_monitor(hwnd, target) {
            return None;
        }
        log::info!("moved \"{}\" to the monitor of the dock it was opened from", wininfo::title(hwnd));
        Some(wininfo::monitor(hwnd))
    }

    /// Dock click / Win+number: launch when nothing is open, minimize the only
    /// active window, cycle when several are open, otherwise bring it forward.
    pub fn activate_entry(&mut self, entry: &Entry) {
        let Some(&first) = entry.windows.first() else {
            if let Some(target) = self.entry_launch(entry) {
                launch::open(target);
            }
            return;
        };
        match self.foreground.filter(|fg| entry.active && entry.windows.contains(fg)) {
            // Windows can leave a minimized window as the foreground one when
            // nothing else takes activation; a click then means "bring it back".
            Some(fg) if entry.windows.len() == 1 && !wininfo::is_minimized(fg) => wininfo::minimize(fg),
            Some(fg) if entry.windows.len() == 1 => self.focus(fg),
            Some(fg) => {
                let i = entry.windows.iter().position(|&h| h == fg).unwrap_or(0);
                self.focus(entry.windows[(i + 1) % entry.windows.len()]);
            }
            None => {
                let recent = entry.windows.iter().copied().max_by_key(|h| self.last_active(*h));
                self.focus(recent.or(entry.recent).unwrap_or(first));
            }
        }
    }

    /// Mouse wheel over a dock icon: the next (or previous) of the app's
    /// windows, or its most recent one when the app is not in front.
    pub fn cycle_entry(&mut self, entry: &Entry, forward: bool) {
        let count = entry.windows.len();
        if count == 0 {
            return;
        }
        let current = self.foreground.and_then(|fg| entry.windows.iter().position(|&h| h == fg));
        let next = match current {
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
            None => {
                let recent = entry.windows.iter().copied().max_by_key(|h| self.last_active(*h));
                return self.focus(recent.or(entry.recent).unwrap_or(entry.windows[0]));
            }
        };
        self.focus(entry.windows[next]);
    }

    fn last_active(&self, hwnd: HWND) -> u64 {
        self.windows.iter().find(|w| w.hwnd == hwnd).map_or(0, |w| w.last_active)
    }

    pub fn focus(&mut self, hwnd: HWND) {
        wininfo::activate(hwnd);
    }

    pub fn contains(&self, hwnd: HWND) -> bool {
        self.windows.iter().any(|w| w.hwnd == hwnd)
    }

    /// Windows on `monitor`, most recently active first.
    pub fn monitor_windows(&self, monitor: HMONITOR) -> Vec<HWND> {
        let mut windows: Vec<&TrackedWindow> = self.windows.iter().filter(|w| w.monitor == monitor).collect();
        windows.sort_by_key(|w| std::cmp::Reverse(w.last_active));
        windows.into_iter().map(|w| w.hwnd).collect()
    }

    /// Every tracked window, most recently active first.
    pub fn all_windows(&self) -> Vec<HWND> {
        let mut windows: Vec<&TrackedWindow> = self.windows.iter().collect();
        windows.sort_by_key(|w| std::cmp::Reverse(w.last_active));
        windows.into_iter().map(|w| w.hwnd).collect()
    }

    // ---- per-window lookups (switcher, overview, previews) ----

    pub fn window_app_name(&self, hwnd: HWND) -> &str {
        let Some(window) = self.windows.iter().find(|w| w.hwnd == hwnd) else {
            return "";
        };
        match self.pinned.iter().find(|p| p.matches(&window.identity)) {
            Some(pinned) => &pinned.name,
            None => self.apps.get(&window.identity.key()).map_or("", |a| a.name.as_str()),
        }
    }

    pub fn window_icon(&self, hwnd: HWND) -> Option<(String, &IWICBitmapSource)> {
        let window = self.windows.iter().find(|w| w.hwnd == hwnd)?;
        match self.pinned.iter().position(|p| p.matches(&window.identity)) {
            Some(i) => self.pinned[i].icon.as_ref().map(|icon| (format!("pin:{}", self.pinned[i].target), icon)),
            None => {
                let key = window.identity.key();
                self.apps.get(&key)?.icon.as_ref().map(|icon| (format!("app:{key:?}"), icon))
            }
        }
    }

    // ---- pinning ----

    /// Pins a running app at `at` (clamped). Returns whether the dock changed.
    pub fn pin(&mut self, entry: &Entry, at: usize) -> bool {
        let EntrySource::Running(key) = &entry.source else {
            return false;
        };
        let (Some(wic), Some(app)) = (self.wic.as_ref(), self.apps.get(key)) else {
            return false;
        };
        let Some(mut pinned) = Pinned::resolve(wic, &app.launch, self.icon_px) else {
            return false;
        };
        // The running windows define the identity even when the launch target
        // resolves to something else (a launcher stub, say).
        if let Some(window) = entry.windows.first().and_then(|h| self.windows.iter().find(|w| w.hwnd == *h))
            && !pinned.matches(&window.identity) {
                pinned.aumid = window.identity.aumid.clone().or(pinned.aumid);
                pinned.exe = Some(window.identity.exe.clone());
            }
        let at = at.min(self.pinned.len());
        self.pinned.insert(at, pinned);
        self.save_pins();
        true
    }

    pub fn unpin(&mut self, index: usize) -> bool {
        if index >= self.pinned.len() {
            return false;
        }
        self.pinned.remove(index);
        // Its open windows become an ordinary running entry.
        for i in 0..self.windows.len() {
            let identity = self.windows[i].identity.clone();
            let key = identity.key();
            if !self.pinned.iter().any(|p| p.matches(&identity)) && !self.apps.contains_key(&key) {
                self.clock += 1;
                // The icon is on screen already: read it back at once rather
                // than blink through a placeholder.
                let cached = self.wic.as_ref().and_then(|wic| AppInfo::cached(wic, &identity, self.icon_px, self.clock));
                let info = cached.unwrap_or_else(|| self.app_info(&identity, self.clock));
                self.apps.insert(key, info);
            }
        }
        self.save_pins();
        true
    }

    pub fn move_pinned(&mut self, from: usize, to: usize) -> bool {
        if from >= self.pinned.len() {
            return false;
        }
        let to = to.min(self.pinned.len() - 1);
        if from == to {
            return false;
        }
        let item = self.pinned.remove(from);
        self.pinned.insert(to, item);
        self.save_pins();
        true
    }

    pub fn pins_revision(&self) -> u64 {
        self.pins_revision
    }

    fn save_pins(&mut self) {
        self.pins_revision += 1;
        self.placement = None;
        let targets: Vec<String> = self.pinned.iter().map(|p| p.target.clone()).collect();
        crate::model::pins::save(&targets);
    }
}

/// The unread count an app puts at the start of its title: "(3) Inbox",
/// "[12] Chat", "(99+) Messenger". Browsers, mail and chat apps do this
/// (Windows has no API to read the taskbar's own badges).
pub fn badge_of(title: &str) -> Option<u32> {
    let title = title.trim_start();
    let close = match title.chars().next()? {
        '(' => ')',
        '[' => ']',
        _ => return None,
    };
    let (inner, rest) = title[1..].split_once(close)?;
    // A bare number in brackets followed by more title, not "(1)" alone.
    if rest.trim().is_empty() {
        return None;
    }
    let digits = inner.strip_suffix('+').unwrap_or(inner);
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&n| n > 0)
}

unsafe extern "system" fn collect(hwnd: HWND, data: windows::Win32::Foundation::LPARAM) -> BOOL {
    unsafe { (*(data.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hwnd(n: usize) -> HWND {
        HWND(n as *mut _)
    }

    fn identity(aumid: Option<&str>, exe: &str) -> Identity {
        Identity { aumid: aumid.map(str::to_owned), exe: exe.to_owned() }
    }

    fn model_with(pinned: Vec<Pinned>, windows: &[(usize, Identity, u64)]) -> WindowModel {
        let mut model = WindowModel::empty(pinned);
        for (n, id, last_active) in windows {
            model.clock += 1;
            model.apps.entry(id.key()).or_insert(AppInfo {
                name: id.exe.clone(),
                icon: None,
                launch: id.exe.clone(),
                first_seen: model.clock,
            });
            model.windows.push(TrackedWindow {
                hwnd: hwnd(*n),
                identity: id.clone(),
                monitor: HMONITOR::default(),
                last_active: *last_active,
                flashing: false,
                badge: None,
            });
        }
        model
    }

    fn pin(exe: &str) -> Pinned {
        Pinned { target: exe.into(), name: exe.into(), aumid: None, exe: Some(exe.into()), icon: None }
    }

    #[test]
    fn lookup_answer_fills_in_the_placeholder() {
        let code = identity(None, r"c:\apps\code.exe");
        let mut model = model_with(vec![], &[(1, code.clone(), 1)]);
        model.looking_up.insert(code.key());
        let found = app_lookup::Found {
            identity: code.clone(),
            icon_px: model.icon_px,
            name: "Visual Studio Code".into(),
            launch: "shell:AppsFolder\\code".into(),
            pixels: None,
        };
        assert!(model.apply_lookups(vec![found]));
        assert!(model.looking_up.is_empty());
        let entry = &model.entries(None)[0];
        assert_eq!(model.entry_name(entry), "Visual Studio Code");
        assert_eq!(model.entry_launch(entry), Some("shell:AppsFolder\\code"));
    }

    #[test]
    fn lookup_answer_for_a_closed_app_is_dropped() {
        let mut model = model_with(vec![], &[]);
        let gone = identity(None, r"c:\apps\gone.exe");
        model.looking_up.insert(gone.key());
        let found = app_lookup::Found { identity: gone, icon_px: model.icon_px, name: "Gone".into(), launch: String::new(), pixels: None };
        assert!(!model.apply_lookups(vec![found]));
        assert!(model.looking_up.is_empty());
    }

    #[test]
    fn new_windows_are_looked_up_off_the_ui_thread() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut model = model_with(vec![], &[]);
        model.wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();
        assert!(model.wic.is_some());
        // An ordinary program, and a process we may not query.
        for (n, exe) in [(1, r"c:\windows\system32\notepad.exe"), (2, "hwnd:40408")] {
            let id = identity(None, exe);
            model.insert(TrackedWindow {
                hwnd: hwnd(n), identity: id.clone(), monitor: HMONITOR::default(), last_active: 0, flashing: false, badge: None,
            });
            assert!(model.looking_up.contains(&id.key()), "{exe} was not handed to the lookup thread");
            assert!(model.apps[&id.key()].icon.is_none(), "{exe} was resolved on the calling thread");
        }
    }

    #[test]
    fn badges_from_titles() {
        assert_eq!(badge_of("(3) Inbox - Gmail"), Some(3));
        assert_eq!(badge_of("[12] Chat"), Some(12));
        assert_eq!(badge_of("(99+) Messenger"), Some(99));
        assert_eq!(badge_of("Inbox (3)"), None, "only a leading count");
        assert_eq!(badge_of("(0) Inbox"), None);
        assert_eq!(badge_of("(1)"), None, "nothing after it");
        assert_eq!(badge_of("(beta) App"), None);
        assert_eq!(badge_of("(2024) Report"), None, "a year, not a count");
        assert_eq!(badge_of("(120) Feed"), Some(120));
        assert_eq!(badge_of(""), None);
    }

    #[test]
    fn entry_badge_is_the_largest_of_its_windows() {
        let mail = identity(None, "mail.exe");
        let mut model = model_with(vec![], &[(1, mail.clone(), 1), (2, mail, 2)]);
        model.windows[0].badge = Some(2);
        model.windows[1].badge = Some(5);
        assert_eq!(model.entries(None)[0].badge, Some(5));
    }

    #[test]
    fn pinned_first_then_running_in_first_seen_order() {
        let model = model_with(
            vec![pin("a.exe"), pin("b.exe")],
            &[
                (1, identity(None, "c.exe"), 1),
                (2, identity(None, "a.exe"), 2),
                (3, identity(Some("pkg!app"), "host.exe"), 3),
                (4, identity(None, "c.exe"), 4),
            ],
        );
        let entries = model.entries(None);
        let sources: Vec<_> = entries.iter().map(|e| e.source.clone()).collect();
        assert_eq!(
            sources,
            vec![
                EntrySource::Pinned(0),
                EntrySource::Pinned(1),
                EntrySource::Running(AppKey::Exe("c.exe".into())),
                EntrySource::Running(AppKey::Aumid("pkg!app".into())),
            ]
        );
        assert_eq!(entries[0].windows, vec![hwnd(2)]);
        assert!(entries[1].windows.is_empty());
        assert_eq!(entries[2].windows, vec![hwnd(1), hwnd(4)]);
        assert_eq!(entries[2].recent, Some(hwnd(4)));
    }

    #[test]
    fn foreground_marks_entry_active() {
        let mut model = model_with(vec![], &[(1, identity(None, "x.exe"), 1), (2, identity(None, "y.exe"), 2)]);
        model.foreground = Some(hwnd(2));
        let entries = model.entries(None);
        assert!(!entries[0].active);
        assert!(entries[1].active);
    }

    #[test]
    fn foreground_handed_back_without_an_event_is_recovered() {
        let mut model = model_with(vec![], &[(1, identity(None, "settings.exe"), 1), (2, identity(None, "console.exe"), 2)]);
        model.foreground = Some(hwnd(2));
        assert!(model.remove(hwnd(2)));
        assert!(model.recover_foreground(|| hwnd(1)));
        assert_eq!(model.foreground, Some(hwnd(1)));
        assert!(model.entries(None)[0].active);
    }

    #[test]
    fn known_foreground_is_not_asked_for_again() {
        let mut model = model_with(vec![], &[(1, identity(None, "a.exe"), 1), (2, identity(None, "b.exe"), 2)]);
        model.foreground = Some(hwnd(1));
        assert!(!model.recover_foreground(|| unreachable!()));
        assert_eq!(model.foreground, Some(hwnd(1)));
    }

    #[test]
    fn monitor_windows_are_most_recent_first() {
        let mut model = model_with(vec![], &[(1, identity(None, "a.exe"), 1), (2, identity(None, "b.exe"), 3)]);
        model.windows.push(TrackedWindow {
            hwnd: hwnd(3), identity: identity(None, "c.exe"), monitor: HMONITOR(7 as *mut _), last_active: 9, flashing: false, badge: None,
        });
        assert_eq!(model.monitor_windows(HMONITOR::default()), vec![hwnd(2), hwnd(1)]);
        assert!(model.contains(hwnd(3)) && !model.contains(hwnd(4)));
    }

    #[test]
    fn monitor_filter_hides_other_monitors() {
        let mut model = model_with(vec![pin("a.exe")], &[(1, identity(None, "a.exe"), 1), (2, identity(None, "z.exe"), 2)]);
        model.windows[1].monitor = HMONITOR(7 as *mut _);
        let entries = model.entries(Some(HMONITOR::default()));
        assert_eq!(entries.len(), 1, "pinned stays, z.exe is on another monitor");
        assert_eq!(entries[0].windows, vec![hwnd(1)]);
    }
}
