//! Shell process: owns the UI thread, its message loop, the window model and
//! every bar.
//!
//! wdock runs on top of explorer (see `explorer`): explorer stays the real
//! shell with its taskbar hidden, wdock provides the top bar, dock and tray.
//! Shortcuts (the emergency quit plus the configurable `[shortcuts]`) are
//! registered with `RegisterHotKey`; no keyboard hook.
//!
//! Bars are cheap to recreate, so any change to monitors, DPI, theme or the
//! GPU device simply rebuilds all of them (debounced) from the current config.
//! The window model outlives rebuilds; bars only hold a reference to it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_Q,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW,
    GetForegroundWindow, GetMessageW, KillTimer, MSG, PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_POWERSETTINGCHANGE,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW, SetTimer,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    TranslateMessage, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, WM_APP, WM_CLIPBOARDUPDATE, WM_DESTROY,
    WM_ENDSESSION, WM_HOTKEY, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_TIMECHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{Result, w};

use crate::Mode;
use crate::explorer;
use crate::instance::SingleInstance;
use crate::lifecycle;
use crate::model::config::{self, AutoHide, Config, MonitorScope, ShortcutsConfig};
use crate::model::search::Tool;
use crate::model::shortcuts;
use crate::model::pins;
use crate::model::windows::{self as window_model, WindowModel};
use crate::platform::appbar::{self, Edge};
use crate::platform::clipboard;
use crate::platform::config_watch;
use crate::platform::monitors::{self, Monitor};
use crate::platform::tray_host::{self, TrayEvent, TrayHost, WM_APP_TRAY};
use crate::platform::winevents::{self, WM_APP_WINEVENTS};
use crate::platform::wininfo;
use crate::platform::virtual_desktops;
use crate::services::apps_index::{self, WM_APP_INDEX};
use crate::services::media::{self, WM_APP_MEDIA};
use crate::services::privacy::{self, WM_APP_PRIVACY};
use crate::services::{self, WM_APP_STATUS, timers};
use crate::ui::backdrop::Corners;
use crate::ui::bar::{self, BarSpec};
use crate::ui::dock;
use crate::ui::gfx::Gfx;
use crate::ui::island;
use crate::ui::popup::{self, PopupContext};
use crate::ui::theme::Theme;
use crate::ui::topbar::TopBar;

/// Ctrl+Alt+Shift+Q always quits wdock, even when the UI is broken.
const HOTKEY_EMERGENCY_EXIT: i32 = 1;
const HOTKEY_LAUNCHER: i32 = 2;
const HOTKEY_OVERVIEW: i32 = 3;
const HOTKEY_CLIPBOARD: i32 = 4;
const HOTKEY_BOOKMARKS: i32 = 5;
const CONFIGURABLE_HOTKEYS: [i32; 4] = [HOTKEY_LAUNCHER, HOTKEY_OVERVIEW, HOTKEY_CLIPBOARD, HOTKEY_BOOKMARKS];

const WM_APP_REBUILD: u32 = WM_APP + 1;
/// The window model changed outside a WinEvent batch (pinning).
const WM_APP_NOTIFY: u32 = WM_APP + 4;
/// An AppBar notification says a full-screen app came or went.
const WM_APP_FULLSCREEN: u32 = WM_APP + 5;
/// The settings panel saved a key to config.toml: reload it and rebuild.
const WM_APP_CONFIG: u32 = WM_APP + 24;
const WM_APP_ISLAND_APPEARANCE: u32 = WM_APP + 25;
const WM_APP_LYRICS: u32 = WM_APP + 26;
/// The user asked for a reload; also posted by `wdock --reload`.
pub const WM_APP_RELOAD: u32 = WM_APP + 28;
/// config.toml changed on disk (an editor, the setup, or the settings panel).
const WM_APP_CONFIG_FILE: u32 = WM_APP + 40;
/// The lookup thread found the name and icon of a newly seen app.
const WM_APP_LOOKUP: u32 = WM_APP + 41;
/// The pointer reached the bottom edge of another monitor (dock follow mode);
/// lParam is that monitor.
const WM_APP_DOCK_FOLLOW: u32 = WM_APP + 42;
/// Something may have ended, hidden or uncovered a launcher timer.
const WM_APP_TIMERS: u32 = WM_APP + 43;
/// Slower than this, a window-event batch is what makes the UI feel laggy.
const SLOW_EVENTS: Duration = Duration::from_millis(100);
/// Any message handled slower than this delays clicks on the bars, tray
/// menus included, so it is logged with what was being handled.
const SLOW_MESSAGE: Duration = Duration::from_millis(250);
const TIMER_REBUILD: usize = 1;
const TIMER_RECLAIM: usize = 3;
const TIMER_POMODORO: usize = 4;
const TIMER_APPBAR: usize = 5;
const TIMER_PORTAL: usize = 6;
const TIMER_LEAVE_GAME: usize = 7;
const TIMER_TIMERS: usize = 8;
/// A game switching display modes briefly stops covering its monitor. Bars
/// shown in that gap knock it out of exclusive full screen, so while the same
/// process stays in front, leaving game mode waits this long and checks again.
const LEAVE_GAME_MS: u32 = 1500;
/// A new connection can pass through portal-like states while Windows probes
/// it, so a browser only opens if the portal is still there after this delay.
const PORTAL_SETTLE_MS: u32 = 3000;
/// Explorer applies a reservation asynchronously; check it this long after.
const APPBAR_CHECK_MS: u32 = 1500;
/// Some apps (Steam) ignore a TaskbarCreated that arrives soon after another
/// one, e.g. ours at start right after explorer's or a previous wdock's.
/// One more broadcast a little later catches them; duplicate adds are refused.
const RECLAIM_DELAY_MS: u32 = 5000;
const REBUILD_DEBOUNCE_MS: u32 = 250;
const HSHELL_WINDOWACTIVATED: usize = 4;
const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
const HSHELL_FLASH: usize = 0x8006;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static SHELLHOOK_MSG: AtomicU32 = AtomicU32::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Explorer's taskbar we last saw; a new one means explorer restarted.
    static EXPLORER_TASKBAR: Cell<Option<HWND>> = const { Cell::new(None) };
}

fn main_hwnd() -> HWND {
    HWND(MAIN_HWND.load(Ordering::Relaxed) as *mut _)
}

fn post_main(msg: u32) {
    let _ = unsafe { PostMessageW(Some(main_hwnd()), msg, WPARAM(0), LPARAM(0)) };
}

/// Repaints every bar and popup after a model change made outside WinEvents.
pub fn notify_model() {
    post_main(WM_APP_NOTIFY);
}

/// Called from the lookup thread when an app's name and icon are ready.
pub fn notify_app_lookup() {
    post_main(WM_APP_LOOKUP);
}

/// Repaint island views when externally supplied lyrics or background change.
pub fn notify_lyrics() {
    post_main(WM_APP_LYRICS);
}


/// Checks the bars' reserved strips shortly (explorer applies them asynchronously).
fn check_appbars_later() {
    unsafe { SetTimer(Some(main_hwnd()), TIMER_APPBAR, APPBAR_CHECK_MS, None) };
}

/// Reloads config.toml and rebuilds the bars (called after the settings panel saves).
pub fn reload_config() {
    post_main(WM_APP_CONFIG);
}

/// Rebuilds everything wdock put on screen, for when it misbehaves.
pub fn reload() {
    post_main(WM_APP_RELOAD);
}

/// Applies island appearance and tab order without rebuilding the AppBars.
pub fn reload_island_appearance() {
    post_main(WM_APP_ISLAND_APPEARANCE);
}

/// Re-evaluates game mode soon (from an AppBar notification).
pub fn recheck_fullscreen() {
    post_main(WM_APP_FULLSCREEN);
}

/// Looks at the launcher's timers once the current message is done.
pub fn check_timers() {
    post_main(WM_APP_TIMERS);
}

/// Arms (or with `None` cancels) the one-shot timer for the Pomodoro phase end.
pub fn schedule_pomodoro(delay_ms: Option<u32>) {
    schedule(TIMER_POMODORO, delay_ms);
}

/// The same for the launcher timer that ends first.
pub fn schedule_timers(delay_ms: Option<u32>) {
    schedule(TIMER_TIMERS, delay_ms);
}

fn schedule(id: usize, delay_ms: Option<u32>) {
    let hwnd = main_hwnd();
    if hwnd.is_invalid() {
        return;
    }
    match delay_ms {
        Some(ms) => unsafe {
            SetTimer(Some(hwnd), id, ms, None);
        },
        None => unsafe {
            let _ = KillTimer(Some(hwnd), id);
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebuildReason {
    Display = 0,
    Theme = 1,
    DeviceLost = 2,
}

/// Asks the main window to rebuild all bars shortly. Safe to call from any wndproc.
pub fn request_rebuild(reason: RebuildReason) {
    let hwnd = main_hwnd();
    if !hwnd.is_invalid() {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_REBUILD, WPARAM(reason as usize), LPARAM(0)) };
    }
}

struct Shell {
    config: Config,
    model: Rc<RefCell<WindowModel>>,
    gfx: Option<Rc<Gfx>>,
    /// Every bar window with the monitor it sits on.
    bars: Vec<(HWND, HMONITOR)>,
    /// Top-bar strips used to keep a foreground window from extending behind them.
    topbar_strips: Vec<(RECT, i32)>,
    /// The last window moved below the top bar and where it was before.
    topbar_moved: Cell<Option<(HWND, RECT)>>,
    /// When that move happened, so a minimize right after names the cause
    /// (issue #54: Settings minimized itself on a second monitor).
    topbar_moved_at: Cell<Option<std::time::Instant>>,
    pending_device_lost: bool,
    /// The monitor whose bars are hidden under a full-screen app (game mode).
    fullscreen: Option<HMONITOR>,
    /// A rebuild that waits for the full-screen app to leave.
    deferred_rebuild: bool,
    /// The process of the full-screen app that started game mode.
    game_process: u32,
    /// The leave-game delay ran out; the next check may show the bars.
    leave_confirmed: bool,
    /// `dock.monitors = "follow"`: the monitor the dock is on now.
    dock_monitor: Option<HMONITOR>,
    /// The dock's windows (also in `bars`), to move them alone.
    dock_windows: Vec<HWND>,
    /// Edge strips on the other monitors that call the dock over.
    dock_triggers: Vec<(HWND, HMONITOR)>,
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
}

/// Runs `f` on the shell. Windows can *send* a message to the main window (a
/// power broadcast, for one) while `rebuild` is inside a system call; the
/// shell is already in use then, so catch up with posted messages afterwards.
#[track_caller]
fn with_shell(f: impl FnOnce(&mut Shell)) {
    let caller = std::panic::Location::caller();
    SHELL.with(|shell| match shell.try_borrow_mut() {
        Ok(mut shell) => {
            if let Some(shell) = shell.as_mut() {
                f(shell);
            }
        }
        Err(_) => {
            log::info!("shell busy for the message at {}:{}; catching up later", caller.file(), caller.line());
            post_main(WM_APP_FULLSCREEN);
            post_main(WM_APP_NOTIFY);
        }
    });
}

impl Shell {
    fn rebuild(&mut self) {
        self.destroy_bars();
        wininfo::set_game_rules(&self.config.game_mode);
        register_shortcuts(main_hwnd(), &self.config.shortcuts);
        crate::ui::text::set_ui_font(&self.config.appearance.font);
        island::configure(&self.config.island);
        self.configure_clipboard();
        if std::mem::take(&mut self.pending_device_lost) {
            self.gfx = None;
        }
        let gfx = match &self.gfx {
            Some(gfx) => gfx.clone(),
            None => match Gfx::new(self.config.performance.renderer) {
                Ok(gfx) => self.gfx.insert(Rc::new(gfx)).clone(),
                Err(err) => {
                    log::error!("graphics init failed: {err}");
                    return;
                }
            },
        };
        let theme = Rc::new(Theme::resolve(&self.config.appearance));

        let monitors = monitors::enumerate();
        let max_scale = monitors.iter().map(|m| m.scale).fold(1.0, f32::max);
        self.model.borrow_mut().set_icon_size(self.config.dock.icon_source_size(max_scale));
        self.model.borrow_mut().refresh_monitors();
        if let Some(primary) = monitors.iter().find(|m| m.primary).or(monitors.first()) {
            popup::set_context(Some(PopupContext {
                gfx: gfx.clone(),
                theme: theme.clone(),
                primary: *primary,
                topbar_height: self.config.topbar.height,
                tray: self.config.tray.clone(),
                model: self.model.clone(),
            }));
        }
        log::info!("rebuilding bars for {} monitor(s), dark={}", monitors.len(), theme.dark);
        self.dock_monitor = (self.config.dock.monitors == MonitorScope::Follow).then(|| follow_target(self.dock_monitor, &monitors));
        let foreground = unsafe { GetForegroundWindow() };
        let held = wininfo::is_fullscreen_app(foreground).then(|| wininfo::monitor(foreground));
        if held.is_some() {
            log::info!("full-screen app in front: new bars on its monitor start hidden");
        }
        bar::hold_hidden(held);
        for monitor in &monitors {
            let m = monitor.rect;
            if in_scope(self.config.topbar.monitors, monitor, &monitors) {
                match self.create_topbar(&gfx, &theme, monitor) {
                    Ok(hwnd) => {
                        self.bars.push((hwnd, monitor.handle));
                        // Explorer keeps maximized windows below the top bar.
                        let height = (self.config.topbar.height * monitor.scale).round() as i32;
                        let reserved = RECT { bottom: m.top + height, ..m };
                        self.topbar_strips.push((reserved, m.bottom));
                        appbar::register(hwnd, Edge::Top, reserved);
                    }
                    Err(err) => log::error!("failed to create top bar: {err}"),
                }
            }
            if self.config.island.enabled
                && in_scope(self.config.island.monitors.unwrap_or(self.config.topbar.monitors), monitor, &monitors) {
                match island::create(&gfx, &theme, &self.config.island, monitor, self.config.topbar.height) {
                    Ok(hwnd) => self.bars.push((hwnd, monitor.handle)),
                    Err(err) => log::error!("failed to create island: {err}"),
                }
            }
            let dock_here = match self.config.dock.monitors {
                MonitorScope::Follow => self.dock_monitor == Some(monitor.handle),
                scope => in_scope(scope, monitor, &monitors),
            };
            if dock_here {
                self.create_dock(&gfx, &theme, monitor);
            }
        }
        bar::hold_hidden(None);
        // New bars count as visible (held ones are not shown yet); suspend
        // the ones under a game so their views stop drawing.
        self.fullscreen = None;
        self.update_fullscreen();
        // The window that looked full screen may be gone by now (a splash or
        // sign-in window at startup): then nothing above shows the held bars,
        // and the top bar, unlike the dock and island, never shows itself.
        if let Some(held) = held.filter(|&held| self.fullscreen != Some(held)) {
            log::info!("the full-screen app left while the bars were built: showing the held ones");
            for &(hwnd, on) in &self.bars {
                if on == held {
                    bar::suspend(hwnd, false);
                }
            }
        }
        self.create_dock_triggers(&monitors);
        check_appbars_later();
        timers::bars_rebuilt();
    }

    /// Game mode: while a full-screen app is in front, the bars on its monitor
    /// are hidden (no topmost window over the game, nothing repaints) and
    /// notification balloons are held back.
    fn update_fullscreen(&mut self) {
        let foreground = unsafe { GetForegroundWindow() };
        let checked = Instant::now();
        let monitor = wininfo::is_fullscreen_app(foreground).then(|| wininfo::monitor(foreground));
        if checked.elapsed() > SLOW_EVENTS {
            log::warn!("asking whether \"{}\" is full screen took {:?}", wininfo::title(foreground), checked.elapsed());
        }
        let leave_confirmed = std::mem::take(&mut self.leave_confirmed);
        // Still the game, just not covering its monitor right now; or a
        // borderless window took over, as launchers do between a loading
        // screen and the match. Showing the bars in that gap repaints them
        // while the game loads, and hides them again a moment later.
        if monitor.is_none() && self.fullscreen.is_some() && !leave_confirmed
            && (self.game_process != 0 && wininfo::process_id(foreground) == self.game_process
                || wininfo::is_game_like(foreground)) {
            unsafe { SetTimer(Some(main_hwnd()), TIMER_LEAVE_GAME, LEAVE_GAME_MS, None) };
            return;
        }
        let _ = unsafe { KillTimer(Some(main_hwnd()), TIMER_LEAVE_GAME) };
        if monitor.is_some() {
            self.game_process = wininfo::process_id(foreground);
        }
        if monitor.is_none() && !wininfo::is_game_like(foreground) {
            self.keep_foreground_below_topbar(foreground);
        }
        // Follow the foreground app's size changes, except in game mode: there
        // the location hook would wake us for every move inside the game, and
        // leaving full screen is announced by the shell hook and the AppBar
        // notification instead.
        winevents::watch_process(if monitor.is_some() { 0 } else { wininfo::process_id(foreground) });
        clipboard::suspend(main_hwnd(), monitor.is_some());
        if monitor == self.fullscreen {
            return;
        }
        match monitor {
            Some(_) => log::info!("full-screen app \"{}\": hiding bars on its monitor", wininfo::title(foreground)),
            None => log::info!("full-screen app gone: showing bars ({} in front)", wininfo::title(foreground)),
        }
        for &(hwnd, on) in &self.bars {
            let suspended = Some(on) == monitor;
            if suspended != (Some(on) == self.fullscreen) {
                bar::suspend(hwnd, suspended);
            }
        }
        self.fullscreen = monitor;
        self.sync_dock_triggers();
        popup::set_game_mode(monitor.is_some());
        check_timers();
        if monitor.is_none() {
            if std::mem::take(&mut self.deferred_rebuild) {
                log::info!("running the rebuild held back during game mode");
                request_rebuild(RebuildReason::Display);
            }
            // Explorer gives the strip back once the full-screen app is gone.
            check_appbars_later();
        }
    }

    /// Games that run at another resolution change the display mode as they
    /// enter full screen. Rebuilding then would create visible topmost bars
    /// over the game, which takes it out of exclusive full screen, restores
    /// the desktop mode and starts over. Hold the rebuild until it leaves.
    fn rebuild_unless_game(&mut self) {
        let foreground = unsafe { GetForegroundWindow() };
        if self.fullscreen.is_some() || wininfo::is_fullscreen_app(foreground) {
            if !self.deferred_rebuild {
                log::info!("display changed under a full-screen app: rebuild deferred");
            }
            self.deferred_rebuild = true;
            self.update_fullscreen();
            return;
        }
        self.rebuild();
    }

    fn keep_foreground_below_topbar(&self, foreground: HWND) {
        if !wininfo::is_app_window(foreground) {
            return;
        }
        let frame = wininfo::visible_rect(foreground);
        let mut boundary = None::<i32>;
        let mut monitor_bottom = None::<i32>;
        for &(strip, screen_bottom) in &self.topbar_strips {
            if frame.left >= strip.right || frame.right <= strip.left
                || frame.top >= strip.bottom || frame.bottom <= strip.top {
                continue;
            }
            boundary = Some(boundary.map_or(strip.bottom, |y| y.max(strip.bottom)));
            monitor_bottom = Some(monitor_bottom.map_or(screen_bottom, |y| y.max(screen_bottom)));
        }
        let (Some(top), Some(bottom)) = (boundary, monitor_bottom) else { return };
        // A window that went straight back to where it was before we moved it
        // places itself; moving it again only starts a tug of war.
        let before = wininfo::rect(foreground);
        if self.topbar_moved.get() == Some((foreground, before)) {
            return;
        }
        if wininfo::move_below_topbar(foreground, top, bottom) {
            self.topbar_moved.set(Some((foreground, before)));
            self.topbar_moved_at.set(Some(Instant::now()));
            log::info!("moved \"{}\" ({}) below WDock's top bar", wininfo::title(foreground), wininfo::class_name(foreground));
        }
    }

    fn create_topbar(&self, gfx: &Rc<Gfx>, theme: &Rc<Theme>, monitor: &Monitor) -> Result<HWND> {
        let m = monitor.rect;
        let height = (self.config.topbar.height * monitor.scale).round() as i32;
        let spec = BarSpec {
            rect: RECT { left: m.left, top: m.top, right: m.right, bottom: m.top + height },
            scale: monitor.scale,
            corners: Corners::Square,
            activate: false,
        };
        let tray = monitor.primary.then(|| self.config.tray.clone());
        let view = TopBar::new(&self.config.topbar, tray, self.model.clone(), monitor.scale);
        bar::create(gfx.clone(), theme.clone(), spec, Box::new(view))
    }

    fn create_dock(&mut self, gfx: &Rc<Gfx>, theme: &Rc<Theme>, monitor: &Monitor) {
        let m = monitor.rect;
        match dock::create(gfx, theme, &self.config.dock, self.model.clone(), monitor) {
            Ok(windows) => {
                // A dock that never hides keeps maximized windows above it.
                if let (Some(&overlay), AutoHide::Off) = (windows.first(), self.config.dock.auto_hide) {
                    let height = (dock::reserved_height(&self.config.dock) * monitor.scale).round() as i32;
                    appbar::register(overlay, Edge::Bottom, RECT { top: m.bottom - height, ..m });
                }
                self.dock_windows.extend(&windows);
                self.bars.extend(windows.into_iter().map(|hwnd| (hwnd, monitor.handle)));
            }
            Err(err) => log::error!("failed to create dock: {err}"),
        }
    }

    /// Follow mode: a strip along the bottom edge of every monitor but the
    /// dock's. Reaching one moves the dock there.
    fn create_dock_triggers(&mut self, monitors: &[Monitor]) {
        for (hwnd, _) in self.dock_triggers.drain(..) {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        let Some(current) = self.dock_monitor else { return };
        for monitor in monitors.iter().filter(|m| m.handle != current) {
            match dock::create_trigger(monitor, main_hwnd(), WM_APP_DOCK_FOLLOW) {
                Ok(hwnd) => self.dock_triggers.push((hwnd, monitor.handle)),
                Err(err) => log::error!("failed to create a dock trigger: {err}"),
            }
        }
        self.sync_dock_triggers();
    }

    /// Triggers are topmost: none over a full-screen app, a game least of all.
    fn sync_dock_triggers(&self) {
        for &(hwnd, on) in &self.dock_triggers {
            dock::show_trigger(hwnd, Some(on) != self.fullscreen);
        }
    }

    /// Moves the dock alone to `target`, leaving the other bars as they are.
    fn move_dock(&mut self, target: HMONITOR) {
        if self.dock_monitor.is_none() || self.dock_monitor == Some(target) || self.fullscreen.is_some() {
            return;
        }
        let monitors = monitors::enumerate();
        let (Some(monitor), Some(gfx)) = (monitors.iter().find(|m| m.handle == target), self.gfx.clone()) else {
            return;
        };
        log::info!("dock follows the pointer to the monitor at {},{}", monitor.rect.left, monitor.rect.top);
        for hwnd in std::mem::take(&mut self.dock_windows) {
            appbar::unregister(hwnd);
            self.bars.retain(|&(bar, _)| bar != hwnd);
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        self.dock_monitor = Some(target);
        let theme = Rc::new(Theme::resolve(&self.config.appearance));
        self.create_dock(&gfx, &theme, monitor);
        self.create_dock_triggers(&monitors);
    }

    fn destroy_bars(&mut self) {
        self.topbar_strips.clear();
        self.dock_windows.clear();
        for (hwnd, _) in self.dock_triggers.drain(..) {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        for (hwnd, _) in self.bars.drain(..) {
            appbar::unregister(hwnd);
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    fn notify_bars(&self) {
        for &(hwnd, _) in &self.bars {
            bar::notify_model_changed(hwnd);
        }
        popup::notify();
    }

    fn notify_foreground_bars(&self) {
        for &(hwnd, _) in &self.bars {
            bar::notify_foreground_changed(hwnd);
        }
        popup::notify_foreground_changed();
    }

    fn configure_clipboard(&self) {
        if clipboard::configure(
            main_hwnd(),
            self.config.island.clipboard_history,
            self.fullscreen.is_some(),
        ) {
            popup::clipboard_changed();
        }
    }

    /// Applies the saved config live. The settings panel is rebuilt with the
    /// bars (its popups are closed by `rebuild`), so it is reopened if it was open.
    fn reload_config(&mut self, hwnd: HWND) {
        self.apply_config(hwnd, config::load());
    }

    /// The file changed on disk. Applies it when it parses and differs from
    /// what runs (the settings panel's own saves were applied already). Under
    /// a full-screen app the rebuild waits like a display change does.
    fn config_file_changed(&mut self, hwnd: HWND) {
        let config = match config::try_load() {
            Ok(config) => config,
            Err(err) => {
                log::warn!("{err}; keeping the running config");
                return;
            }
        };
        if config == self.config {
            return;
        }
        log::info!("config.toml changed: applying it");
        let foreground = unsafe { GetForegroundWindow() };
        if self.fullscreen.is_some() || wininfo::is_fullscreen_app(foreground) {
            self.adopt(config);
            self.deferred_rebuild = true;
            log::info!("config rebuild deferred until the full-screen app leaves");
            return;
        }
        self.apply_config(hwnd, config);
    }

    /// Takes a new config. Parts that live outside the bars switch at once.
    fn adopt(&mut self, config: Config) {
        if config.performance.renderer != self.config.performance.renderer {
            self.gfx = None;
        }
        self.config = config;
    }

    fn apply_config(&mut self, hwnd: HWND, config: Config) {
        let reopen = popup::settings_reopen();
        self.adopt(config);
        self.rebuild();
        if self.config.island.enabled {
            media::start(hwnd);
        } else {
            media::stop();
        }
        if let Some((anchor, scale)) = reopen {
            popup::toggle_settings(anchor, scale);
        }
    }

    /// Recreates the bars and the GPU objects from a fresh config. The state
    /// is logged first: this is the moment something is known to be wrong.
    fn reload(&mut self, hwnd: HWND) {
        log::info!("reload requested; full-screen monitor: {:?}", self.fullscreen);
        for line in self.bars.iter().filter_map(|&(bar, _)| bar::diagnostics(bar)) {
            log::info!("{line}");
        }
        self.pending_device_lost = true;
        self.reload_config(hwnd);
    }
}

fn in_scope(scope: MonitorScope, monitor: &Monitor, monitors: &[Monitor]) -> bool {
    scope.includes(monitor.primary, monitors::number(monitors, monitor.handle))
}

/// Where a following dock goes after a rebuild: where it was, else the
/// monitor under the pointer, else the primary one.
fn follow_target(current: Option<HMONITOR>, monitors: &[Monitor]) -> HMONITOR {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let known = |m: HMONITOR| monitors.iter().any(|x| x.handle == m);
    if let Some(current) = current.filter(|&m| known(m)) {
        return current;
    }
    let mut point = windows::Win32::Foundation::POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    let under = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY) };
    if known(under) {
        return under;
    }
    monitors.iter().find(|m| m.primary).or(monitors.first()).map_or(under, |m| m.handle)
}

/// Keeps explorer's taskbar out of sight; it re-shows itself now and then.
/// A taskbar we have not seen means explorer restarted: take the tray back
/// (apps re-register with the topmost Shell_TrayWnd) and re-register appbars.
fn enforce_hybrid() {
    if explorer::hide_taskbar() {
        tray_host::reclaim();
    }
    let current = explorer::taskbar();
    if current.is_some() && EXPLORER_TASKBAR.replace(current) != current {
        log::info!("explorer's taskbar (re)appeared: reclaiming the tray");
        tray_host::reclaim();
        request_rebuild(RebuildReason::Display);
    }
}

pub fn run(mode: Mode) -> Result<()> {
    let Some(_instance) = SingleInstance::acquire()? else {
        log::warn!("another wdock shell is already running; exiting");
        return Ok(());
    };
    lifecycle::started();
    if mode == Mode::Shell {
        lifecycle::watch_guard();
    }

    if let Err(err) = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        log::warn!("could not set per-monitor DPI awareness: {err}");
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()? };
    unsafe { windows::Win32::System::Ole::OleInitialize(None)? };

    let hwnd = create_main_window()?;
    MAIN_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
    unsafe {
        SHELLHOOK_MSG.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        TASKBAR_CREATED_MSG.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        if !RegisterShellHookWindow(hwnd).as_bool() {
            log::warn!("RegisterShellHookWindow failed; attention flashes will not show");
        }
    }

    if let Err(err) = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } {
        log::warn!("cannot follow the lock screen; a timer ending there only makes a sound: {err}");
    }

    let config = config::load();
    wininfo::set_game_rules(&config.game_mode);
    register_hotkeys(hwnd)?;
    timers::load();
    window_model::restore_orphans();
    let max_scale = monitors::enumerate().iter().map(|m| m.scale).fold(1.0, f32::max);
    let pinned = pins::load_or_import(&config.dock.pinned);
    // Magnified icons are drawn from the same bitmap, so load it at full size.
    let model = Rc::new(RefCell::new(WindowModel::new(
        &pinned,
        config.dock.icon_source_size(max_scale),
    )));
    // Install hooks before scanning so no window slips through in between.
    let _hooks = winevents::install(hwnd);
    // Known before our tray's own TaskbarCreated broadcast comes back to us.
    EXPLORER_TASKBAR.set(explorer::taskbar());
    if EXPLORER_TASKBAR.get().is_none() {
        log::warn!("explorer is not running: packaged apps, screenshots and Settings need it");
    }
    // Before the tray exists: switching on auto-hide re-orders explorer's
    // taskbar to the top, and our tray must end up above it.
    explorer::hide_taskbar();
    services::start(hwnd);
    if services::portal_due() {
        unsafe { SetTimer(Some(hwnd), TIMER_PORTAL, PORTAL_SETTLE_MS, None) };
    }
    apps_index::start(hwnd);
    if config.island.enabled {
        media::start(hwnd);
        privacy::start(hwnd);
    }
    model.borrow_mut().scan();
    virtual_desktops::start(hwnd);
    config_watch::start(hwnd, WM_APP_CONFIG_FILE);

    SHELL.with_borrow_mut(|shell| {
        shell
            .insert(Shell { config, model, gfx: None, bars: Vec::new(), topbar_strips: Vec::new(), topbar_moved: Cell::new(None), topbar_moved_at: Cell::new(None), pending_device_lost: false, fullscreen: None, deferred_rebuild: false, game_process: 0, leave_confirmed: false, dock_monitor: None, dock_windows: Vec::new(), dock_triggers: Vec::new() })
            .rebuild();
    });
    // Register appbars while Explorer's real Shell_TrayWnd is still the
    // shell API's target. Forwarding appbar IPC through our tray window can
    // lose the shared-memory reply used for position negotiation.
    let tray = TrayHost::create(hwnd).inspect_err(|err| log::error!("tray host failed: {err}")).ok();
    unsafe { SetTimer(Some(hwnd), TIMER_RECLAIM, RECLAIM_DELAY_MS, None) };
    log::info!("shell ready ({mode:?}); Ctrl+Alt+Shift+Q exits");

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        let started = Instant::now();
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Window events log their own breakdown.
        if started.elapsed() > SLOW_MESSAGE && msg.message != WM_APP_WINEVENTS {
            log::warn!("UI thread busy for {:?} with message {:#x} (wparam {:#x}) to \"{}\"",
                started.elapsed(), msg.message, msg.wParam.0, wininfo::class_name(msg.hwnd));
        }
    }

    popup::set_context(None);
    clipboard::stop(hwnd);
    services::stop();
    media::stop();
    privacy::stop();
    apps_index::stop();
    SHELL.with_borrow_mut(|shell| {
        if let Some(mut shell) = shell.take() {
            shell.destroy_bars();
            island::shutdown();
        }
    });
    explorer::restore_taskbar();
    lifecycle::ended();
    // Hand tray icons back to explorer's taskbar.
    drop(tray);
    unsafe { windows::Win32::System::Ole::OleUninitialize(); }
    Ok(())
}

/// wdock's only shortcut besides the emergency quit. Win+Alt+Space does not
/// collide with explorer's; everything else is done with the mouse.
fn register_hotkeys(hwnd: HWND) -> Result<()> {
    unsafe {
        RegisterHotKey(Some(hwnd), HOTKEY_EMERGENCY_EXIT, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_Q.0.into())?;
    }
    Ok(())
}

thread_local! {
    /// The shortcuts registered now, so a rebuild with the same config skips the work.
    static SHORTCUTS: RefCell<Option<ShortcutsConfig>> = const { RefCell::new(None) };
}

/// (Re)registers the configurable shortcuts when they changed. Only
/// `RegisterHotKey`: no keyboard hook, nothing another process can see.
fn register_shortcuts(hwnd: HWND, config: &ShortcutsConfig) {
    if SHORTCUTS.with_borrow(|current| current.as_ref() == Some(config)) {
        return;
    }
    for id in CONFIGURABLE_HOTKEYS {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
    }
    let wanted = [
        (HOTKEY_LAUNCHER, "launcher", &config.launcher),
        (HOTKEY_OVERVIEW, "overview", &config.overview),
        (HOTKEY_CLIPBOARD, "clipboard", &config.clipboard),
        (HOTKEY_BOOKMARKS, "bookmarks", &config.bookmarks),
    ];
    for (id, name, text) in wanted {
        match shortcuts::parse(text) {
            Ok(None) => {}
            Ok(Some(shortcut)) => {
                let modifiers = HOT_KEY_MODIFIERS(shortcut.modifiers) | MOD_NOREPEAT;
                if unsafe { RegisterHotKey(Some(hwnd), id, modifiers, shortcut.vk) }.is_err() {
                    log::warn!("shortcut {name} = \"{text}\" is taken by another app; skipped");
                }
            }
            Err(err) => log::warn!("shortcut {name}: {err}"),
        }
    }
    SHORTCUTS.set(Some(config.clone()));
}

/// Frees the configurable shortcuts while the settings panel records a new
/// one, so pressing the current combination reaches the panel.
pub fn pause_shortcuts() {
    for id in CONFIGURABLE_HOTKEYS {
        let _ = unsafe { UnregisterHotKey(Some(main_hwnd()), id) };
    }
    SHORTCUTS.set(None);
}

pub fn resume_shortcuts() {
    register_shortcuts(main_hwnd(), &config::load().shortcuts);
}

fn unregister_hotkeys(hwnd: HWND) {
    for id in [HOTKEY_EMERGENCY_EXIT].into_iter().chain(CONFIGURABLE_HOTKEYS) {
        let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
    }
    SHORTCUTS.set(None);
}

/// Names every window that was just minimized or restored. It tells a minimize
/// wdock caused (a dock click on an app already in front) from one that follows
/// our top-bar move, and from a third party's: what issue #54 needs to know.
fn log_minimizes(events: &[(u32, HWND)]) {
    for &(event, hwnd) in events {
        if event != EVENT_SYSTEM_MINIMIZESTART && event != EVENT_SYSTEM_MINIMIZEEND {
            continue;
        }
        let pid = wininfo::process_id(hwnd);
        let moved_below_topbar = SHELL.with_borrow(|shell| {
            shell.as_ref().is_some_and(|shell| {
                shell.topbar_moved.get().is_some_and(|(h, _)| h == hwnd)
                    && shell.topbar_moved_at.get().is_some_and(|at| at.elapsed() < Duration::from_secs(2))
            })
        });
        let line = winevents::describe_minimize(&winevents::MinimizeEvent {
            event,
            hwnd: hwnd.0 as isize,
            title: &wininfo::title(hwnd),
            class: &wininfo::class_name(hwnd),
            pid,
            image: &wininfo::process_name(pid),
            by_dock_click: wininfo::minimized_by_wdock(hwnd, Duration::from_secs(2)),
            moved_below_topbar,
        });
        log::info!("{line}");
    }
}

/// Hidden top-level window: unlike a message-only window it receives
/// broadcasts and can register as a shell hook window.
fn create_main_window() -> Result<HWND> {
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        lpszClassName: w!("wdock.Main"),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("wdock.Main"),
            w!("wdock"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

fn open_launcher(hwnd: HWND) {
    apps_index::refresh(hwnd);
    popup::toggle_launcher();
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg != 0 && msg == SHELLHOOK_MSG.load(Ordering::Relaxed) {
        match wparam.0 {
            HSHELL_FLASH => {
                let target = HWND(lparam.0 as *mut _);
                with_shell(|shell| {
                    if shell.model.borrow_mut().set_flashing(target, true) {
                        shell.notify_bars();
                    }
                });
            }
            // User32 tells the shell when a "rude" (full-screen) window
            // activates or stops being full screen; react at once.
            HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => with_shell(Shell::update_fullscreen),
            _ => {}
        }
        return LRESULT(0);
    }
    if msg != 0 && msg == TASKBAR_CREATED_MSG.load(Ordering::Relaxed) {
        // Our own tray broadcasts this too; only a new explorer taskbar matters.
        enforce_hybrid();
        return LRESULT(0);
    }

    match msg {
        WM_CLIPBOARDUPDATE => {
            clipboard::request_capture(hwnd);
            LRESULT(0)
        }
        clipboard::WM_APP_CLIPBOARD => {
            if clipboard::receive(hwnd) {
                popup::clipboard_changed();
            }
            LRESULT(0)
        }
        crate::platform::tray_preferences::WM_TRAY_PREFERENCES => {
            let prefs = crate::platform::tray_preferences::load();
            tray_host::with_tray(|tray| tray.set_windows_preferences(prefs));
            with_shell(|shell| shell.notify_bars());
            LRESULT(0)
        }
        virtual_desktops::WM_DESKTOP_CHANGED => {
            virtual_desktops::refresh();
            with_shell(|shell| shell.notify_bars());
            LRESULT(0)
        }
        WM_APP_WINEVENTS => {
            let started = Instant::now();
            let events = winevents::drain();
            let count = events.len();
            let moved = !events.is_empty();
            let foreground_only = moved && events.iter().all(|(event, _)| *event == EVENT_SYSTEM_FOREGROUND);
            let location_only = moved && events.iter().all(|(event, _)| *event == EVENT_OBJECT_LOCATIONCHANGE);
            log_minimizes(&events);
            // A rapid Alt+Tab sequence is only a foreground change. Shell
            // activation notifications already update full-screen state, so
            // skip taskbar enumeration and the duplicate fullscreen scan here.
            // Location changes arrive continuously while a window is being
            // dragged. Wait for EVENT_SYSTEM_MOVESIZEEND before repositioning
            // it so Windows snap previews and sizing remain in control.
            // Lap times, logged when the batch was slow, to see which step stalls.
            let mut laps = [Duration::ZERO; 4];
            if moved && !foreground_only && !location_only {
                enforce_hybrid();
            }
            laps[0] = started.elapsed();
            with_shell(|shell| {
                let windows_changed = shell.model.borrow_mut().apply(events);
                laps[1] = started.elapsed();
                if moved && !foreground_only && !location_only {
                    shell.update_fullscreen();
                }
                laps[2] = started.elapsed();
                let tray_changed = if foreground_only || location_only {
                    false
                } else {
                    tray_host::with_tray(|tray| tray.prune()).unwrap_or(false)
                };
                laps[3] = started.elapsed();
                // Any window event can change whether a window overlaps the
                // dock (smart auto-hide), so bars always hear about it.
                if windows_changed || tray_changed || (moved && !location_only) {
                    if foreground_only {
                        shell.notify_foreground_bars();
                    } else {
                        shell.notify_bars();
                    }
                }
            });
            if started.elapsed() > SLOW_EVENTS {
                let total = started.elapsed();
                log::warn!("{count} window event(s) held the UI thread for {total:?} (explorer check {:?}, window model {:?}, full-screen check {:?}, tray prune {:?}, bars {:?})",
                    laps[0], laps[1] - laps[0], laps[2] - laps[1], laps[3] - laps[2], total - laps[3]);
            }
            LRESULT(0)
        }
        WM_APP_LOOKUP => {
            let found = crate::services::app_lookup::take();
            if !found.is_empty() {
                with_shell(|shell| {
                    if shell.model.borrow_mut().apply_lookups(found) {
                        shell.notify_bars();
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_DOCK_FOLLOW => {
            let target = HMONITOR(lparam.0 as *mut _);
            with_shell(|shell| shell.move_dock(target));
            LRESULT(0)
        }
        WM_APP_TRAY => {
            for event in tray_host::take_events() {
                match event {
                    TrayEvent::Balloon(balloon) => popup::show_balloon(balloon),
                    TrayEvent::Removed(id) => popup::hide_balloon_for(id),
                }
            }
            with_shell(|shell| shell.notify_bars());
            LRESULT(0)
        }
        WM_APP_MEDIA => {
            island::media_changed();
            LRESULT(0)
        }
        WM_APP_LYRICS => {
            island::lyrics_changed();
            LRESULT(0)
        }
        WM_APP_PRIVACY => {
            island::media_changed();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_POMODORO => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_POMODORO) };
            island::pomodoro_due();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_TIMERS => {
            timers::check();
            LRESULT(0)
        }
        WM_APP_TIMERS => {
            timers::check();
            LRESULT(0)
        }
        WM_TIMECHANGE => {
            timers::clock_changed();
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK => timers::set_locked(true),
                WTS_SESSION_UNLOCK => timers::set_locked(false),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_INDEX => {
            apps_index::receive();
            LRESULT(0)
        }
        WM_APP_STATUS => {
            if services::handle_message(wparam, lparam) {
                with_shell(|shell| shell.notify_bars());
            }
            if wparam.0 == services::KIND_NETWORK && services::portal_due() {
                unsafe { SetTimer(Some(hwnd), TIMER_PORTAL, PORTAL_SETTLE_MS, None) };
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // Waking up: a timer may have ended during sleep. Modern Standby does
            // not always announce a resume, so look on every power event.
            check_timers();
            if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                // DDC/CI probing talks to the monitors; a game resumed in
                // full screen may be switching their mode. Probe once it leaves.
                with_shell(|shell| {
                    if shell.fullscreen.is_some() || wininfo::is_fullscreen_app(unsafe { GetForegroundWindow() }) {
                        log::info!("resumed under a full-screen app: display refresh deferred");
                        shell.deferred_rebuild = true;
                    } else {
                        services::refresh_displays();
                    }
                });
            }
            let saver_changed = wparam.0 as u32 == PBT_POWERSETTINGCHANGE && services::power::power_setting_changed(lparam);
            if saver_changed || ((wparam.0 as u32 == PBT_POWERSETTINGCHANGE || wparam.0 as u32 == PBT_APMPOWERSTATUSCHANGE)
                && services::refresh_power()) {
                with_shell(|shell| shell.notify_bars());
            }
            LRESULT(1)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_EMERGENCY_EXIT => {
                    log::info!("emergency exit hotkey pressed");
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
                // A popup over a game in exclusive full screen takes it out
                // of full screen and minimizes it, like the bars used to.
                id @ (HOTKEY_LAUNCHER | HOTKEY_CLIPBOARD | HOTKEY_BOOKMARKS) if wininfo::exclusive_fullscreen() => {
                    log::info!("shortcut {id} ignored: a game holds exclusive full screen");
                }
                HOTKEY_LAUNCHER => open_launcher(hwnd),
                HOTKEY_OVERVIEW if !popup::game_mode() => popup::toggle_overview(),
                HOTKEY_CLIPBOARD => popup::toggle_tool_at_cursor(Tool::Clipboard),
                HOTKEY_BOOKMARKS => popup::toggle_tool_at_cursor(Tool::Bookmarks),
                _ => {}
            }
            LRESULT(0)
        }
        // Sign-out or shutdown: put explorer's taskbar setting back so it is
        // saved unchanged. A cancelled sign-out re-hides it.
        WM_QUERYENDSESSION => {
            explorer::restore_taskbar();
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                lifecycle::ended();
            }
            LRESULT(0)
        }
        WM_APP_NOTIFY => {
            with_shell(|shell| shell.notify_bars());
            LRESULT(0)
        }
        WM_APP_FULLSCREEN => {
            with_shell(Shell::update_fullscreen);
            LRESULT(0)
        }
        WM_APP_CONFIG => {
            with_shell(|shell| shell.reload_config(hwnd));
            LRESULT(0)
        }
        WM_APP_CONFIG_FILE => {
            with_shell(|shell| shell.config_file_changed(hwnd));
            LRESULT(0)
        }
        WM_APP_RELOAD => {
            with_shell(|shell| shell.reload(hwnd));
            enforce_hybrid();
            tray_host::reclaim();
            LRESULT(0)
        }
        WM_APP_ISLAND_APPEARANCE => {
            with_shell(|shell| {
                let updated = config::load().island;
                shell.config.island.widget_order = updated.widget_order;
                shell.config.island.style = updated.style;
                shell.config.island.notch_width = updated.notch_width;
                shell.config.island.clipboard_history = updated.clipboard_history;
                shell.configure_clipboard();
                island::refresh_appearance();
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_APPBAR => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_APPBAR) };
            // Explorer drops reservations for full-screen apps on purpose.
            let mut idle = false;
            with_shell(|shell| idle = shell.fullscreen.is_none());
            if idle && appbar::verify() {
                check_appbars_later();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_LEAVE_GAME => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_LEAVE_GAME) };
            with_shell(|shell| {
                shell.leave_confirmed = true;
                shell.update_fullscreen();
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_PORTAL => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_PORTAL) };
            // A browser must not take focus from a full-screen game; quick
            // settings still offers the sign-in page.
            if !popup::game_mode() {
                services::open_portal();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_RECLAIM => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_RECLAIM) };
            tray_host::reclaim();
            LRESULT(0)
        }
        WM_APP_REBUILD => {
            if wparam.0 == RebuildReason::DeviceLost as usize {
                with_shell(|shell| shell.pending_device_lost = true);
            }
            // DDC/CI probing talks to the monitors; not while a game is
            // switching their mode. The deferred rebuild asks again later.
            if wparam.0 == RebuildReason::Display as usize
                && !popup::game_mode() && !wininfo::is_fullscreen_app(unsafe { GetForegroundWindow() }) {
                services::refresh_displays();
            }
            unsafe { SetTimer(Some(hwnd), TIMER_REBUILD, REBUILD_DEBOUNCE_MS, None) };
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_REBUILD => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_REBUILD) };
            with_shell(Shell::rebuild_unless_game);
            LRESULT(0)
        }
        WM_DESTROY => {
            clipboard::stop(hwnd);
            unregister_hotkeys(hwnd);
            let _ = unsafe { DeregisterShellHookWindow(hwnd) };
            let _ = unsafe { WTSUnRegisterSessionNotification(hwnd) };
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
