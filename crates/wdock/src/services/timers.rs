//! The launcher's timers at work: one one-shot timer on the main window for
//! the nearest end, a file so a restart keeps them, and the alert. UI thread
//! only.

use std::cell::RefCell;
use std::path::PathBuf;

use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;

use crate::app;
use crate::model::island_storage;
use crate::model::timers::{Alert, Spec, Timer, Timers};
use crate::model::tray::Balloon;
use crate::platform::clock;
use crate::ui::{island, popup, popups::balloon};

#[derive(Default)]
struct State {
    timers: Timers,
    alert: Alert,
    locked: bool,
    /// The bars were rebuilt, taking any alert with them.
    rebuilt: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn path() -> PathBuf {
    crate::paths::local_dir().join("timers.txt")
}

fn save() {
    let text = STATE.with_borrow(|s| s.timers.save(clock::now()));
    let result = if text.is_empty() {
        std::fs::remove_file(path()).or_else(|err| if err.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(err) })
    } else {
        island_storage::write(&path(), &text)
    };
    if let Err(err) = result {
        log::warn!("cannot save the timers: {err}");
    }
}

/// Picks up the timers of the previous run. The first `check` arms them.
pub fn load() {
    let Ok(text) = std::fs::read_to_string(path()) else { return };
    STATE.with_borrow_mut(|s| s.timers = Timers::load(&text, clock::now()));
}

pub fn running() -> Vec<Timer> {
    STATE.with_borrow(|s| s.timers.running(clock::now()))
}

pub fn start(spec: &Spec) {
    STATE.with_borrow_mut(|s| s.timers.add(spec, clock::now(), clock::ZONE));
    save();
    check();
}

pub fn cancel(id: u32) {
    if STATE.with_borrow_mut(|s| s.timers.cancel(id)) {
        save();
        check();
    }
}

/// The system clock changed: the saved due times are off.
pub fn clock_changed() {
    if !running().is_empty() {
        save();
    }
    app::check_timers();
}

pub fn bars_rebuilt() {
    STATE.with_borrow_mut(|s| s.rebuilt = true);
    app::check_timers();
}

pub fn set_locked(locked: bool) {
    STATE.with_borrow_mut(|s| s.locked = locked);
    app::check_timers();
}

/// Rings what is over, shows an alert that is still owed and arms the next
/// wake-up. Under a full-screen app nothing rings and no timer runs; leaving
/// it calls this again. The lock screen only hides the alert, not the sound.
pub fn check() {
    let now = clock::now();
    let game = popup::game_mode();
    let (rang, show, wake) = STATE.with_borrow_mut(|s| {
        let hold = game && !s.locked;
        let done = if hold { Vec::new() } else { s.timers.take_due(now) };
        let rang = done.len();
        let rebuilt = std::mem::take(&mut s.rebuilt);
        let show = s.alert.update(done, game || s.locked, rebuilt, now, clock::ZONE);
        (rang, show, if hold { None } else { s.timers.next_wake(now) })
    });
    // A little late rather than a little early, which would take a second go.
    app::schedule_timers(wake.map(|ms| ms + 20));
    if rang > 0 {
        log::info!("{rang} timer(s) done");
        save();
        let _ = unsafe { MessageBeep(MB_ICONASTERISK) };
    }
    if let Some((title, text)) = show
        && !island::timer_done(&format!("{title}: {text}")) {
            popup::show_balloon(Balloon { icon_id: balloon::TIMER, title: title.into(), text });
        }
}
