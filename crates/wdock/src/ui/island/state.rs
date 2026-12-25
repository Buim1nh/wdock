//! State shared by the islands on every monitor: the Pomodoro, the finished
//! launcher timer and the list of windows, plus the calls the app makes on them.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;

use super::LOG_TARGET;
use crate::app;
use crate::model::config::IslandConfig;
use crate::model::pomodoro::{self, Phase, Pomodoro};
use crate::ui::{bar, popup};

/// Posted to a view with `bar::command` when a Pomodoro phase ended.
pub(super) const CMD_WORK_DONE: usize = 1;
pub(super) const CMD_BREAK_DONE: usize = 2;
pub(super) const CMD_REFRESH_APPEARANCE: usize = 3;
pub(super) const CMD_LYRICS_CHANGED: usize = 4;
pub(super) const CMD_TIMER_DONE: usize = 5;

pub(super) struct Shared {
    pomodoro: Pomodoro,
    lengths: (u32, u32),
    pub(super) views: Vec<HWND>,
    /// The finished timer a view takes with `CMD_TIMER_DONE`.
    pub(super) timer_text: String,
    /// Every view could show it.
    pub(super) timer_shown: bool,
}

thread_local! {
    pub(super) static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// Milliseconds on a monotonic clock, the Pomodoro's time base.
pub(super) fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub(super) fn shared<R>(f: impl FnOnce(&mut Shared) -> R) -> Option<R> {
    SHARED.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Applies the configured Pomodoro lengths. A running timer survives bar
/// rebuilds; changed lengths start over.
pub fn configure(config: &IslandConfig) {
    let lengths = (config.pomodoro_work, config.pomodoro_break);
    SHARED.with_borrow_mut(|shared| match shared {
        Some(shared) if shared.lengths == lengths => {}
        Some(shared) => {
            shared.pomodoro = Pomodoro::new(lengths.0, lengths.1);
            shared.lengths = lengths;
        }
        None => {
            // The lengths picked on the island win over the config defaults.
            let saved = std::fs::read_to_string(saved_path()).map_or(lengths, |text| pomodoro::parse_saved(&text, lengths));
            *shared = Some(Shared { pomodoro: Pomodoro::new(saved.0, saved.1), lengths, views: Vec::new(), timer_text: String::new(), timer_shown: false });
        }
    });
}

fn saved_path() -> std::path::PathBuf {
    crate::paths::local_dir().join("pomodoro.txt")
}

pub(super) fn pomodoro_state() -> Pomodoro {
    shared(|s| s.pomodoro.clone()).unwrap_or_else(|| Pomodoro::new(25, 5))
}

pub(crate) fn notify_views() {
    let views = shared(|s| s.views.clone()).unwrap_or_default();
    for hwnd in views {
        bar::notify_model_changed(hwnd);
    }
}

/// Refreshes appearance and tab order without disturbing AppBars.
pub fn refresh_appearance() {
    let views = shared(|s| s.views.clone()).unwrap_or_default();
    for hwnd in views {
        bar::command(hwnd, CMD_REFRESH_APPEARANCE);
    }
}

pub fn lyrics_changed() {
    let views = shared(|s| s.views.clone()).unwrap_or_default();
    for hwnd in views { bar::post_command(hwnd, CMD_LYRICS_CHANGED); }
}

/// Re-arms the main window's one-shot timer for the end of the running phase.
fn reschedule_pomodoro() {
    let wake = shared(|s| s.pomodoro.next_wake()).flatten();
    app::schedule_pomodoro(wake.map(|at| at.saturating_sub(now_ms()).min(u64::from(u32::MAX - 1)) as u32 + 20));
}

pub(super) fn pomodoro_act(act: impl FnOnce(&mut Pomodoro, u64)) {
    let changed = shared(|s| {
        let before = s.pomodoro.lengths();
        act(&mut s.pomodoro, now_ms());
        let after = s.pomodoro.lengths();
        (before != after).then_some(after)
    })
    .flatten();
    if let Some(lengths) = changed {
        let path = saved_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(err) = std::fs::write(&path, pomodoro::format_saved(lengths)) {
            log::warn!(target: LOG_TARGET, "cannot save pomodoro lengths: {err}");
        }
    }
    reschedule_pomodoro();
    notify_views();
}

/// The main window's Pomodoro timer fired.
pub fn pomodoro_due() {
    let finished = shared(|s| s.pomodoro.tick(now_ms())).flatten();
    reschedule_pomodoro();
    let Some(phase) = finished else {
        return;
    };
    log::info!(target: LOG_TARGET, "pomodoro: {phase:?} finished");
    if !popup::game_mode() {
        let _ = unsafe { MessageBeep(MB_ICONASTERISK) };
    }
    let views = shared(|s| s.views.clone()).unwrap_or_default();
    for hwnd in views {
        bar::command(hwnd, if phase == Phase::Work { CMD_WORK_DONE } else { CMD_BREAK_DONE });
    }
    notify_views();
}

/// Shows a finished launcher timer. False when an island could not (notices
/// off, or expanded under the pointer) or there is none.
pub fn timer_done(text: &str) -> bool {
    let views = shared(|s| {
        s.timer_text = text.to_owned();
        s.timer_shown = !s.views.is_empty();
        s.views.clone()
    });
    for hwnd in views.unwrap_or_default() {
        bar::command(hwnd, CMD_TIMER_DONE);
    }
    shared(|s| s.timer_shown).unwrap_or(false)
}

/// The media snapshot changed (`WM_APP_MEDIA`).
pub fn media_changed() {
    notify_views();
}

pub fn shutdown() {
    SHARED.set(None);
}
