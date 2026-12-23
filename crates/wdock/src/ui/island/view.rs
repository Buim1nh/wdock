//! The island as a bar window: pointer, wheel, timers, commands and painting.

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, KillTimer, SW_HIDE, SW_SHOWNOACTIVATE, SetTimer, ShowWindow};

use super::layout::{EXPANDED_RADIUS, expansion_from, frame_rect, in_hover_area, ramp, wheel_step};
use super::notice::{Notice, NoticeVisual, notice_for, privacy_notice};
use super::state::{
    CMD_BREAK_DONE, CMD_LYRICS_CHANGED, CMD_REFRESH_APPEARANCE, CMD_TIMER_DONE, CMD_WORK_DONE, notify_views, pomodoro_act,
    pomodoro_state, shared,
};
use super::style::{build_formats, lerp};
use super::{
    GLYPH_TIMER, Hot, Island, LEAVE_DELAY_MS, TIMER_ANIMATE, TIMER_EQ, TIMER_LEAVE, TIMER_LYRICS_MOTION, TIMER_NOTICE,
    TIMER_PIN_TOP, TIMER_TICK, Tab, configured_tabs,
};
use crate::model::config::IslandStyle;
use crate::model::island_files;
use crate::model::pomodoro::Phase;
use crate::model::timers::SHOW_MS;
use crate::platform::island_drag;
use crate::services::media::{self, Command};
use crate::services::{self, privacy};
use crate::ui::bar::{Button, PaintCx, View};
use crate::ui::gfx::{rect, rgba, rounded};
use crate::ui::popup;

impl View for Island {
    fn attach(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        if self.file_shelf {
            island_files::init();
            self.drop_registered = island_drag::register(hwnd);
        }
        shared(|s| s.views.push(hwnd));
        self.schedule();
    }

    fn destroy(&mut self) {
        if self.drop_registered { island_drag::unregister(self.hwnd); self.drop_registered = false; }
    }

    fn frame(&self) -> Option<RECT> {
        let mut frame = frame_rect(self.monitor, self.size, self.scale, self.bar_height);
        if self.style == IslandStyle::Notch { frame.bottom -= frame.top - self.monitor.top; frame.top = self.monitor.top; }
        Some(frame)
    }

    fn suspend(&mut self, suspended: bool) -> bool {
        self.suspended = suspended;
        unsafe {
            if suspended {
                for timer in [TIMER_ANIMATE, TIMER_NOTICE, TIMER_TICK, TIMER_EQ, TIMER_LEAVE, TIMER_LYRICS_MOTION, TIMER_PIN_TOP] {
                    let _ = KillTimer(Some(self.hwnd), timer);
                }
                self.animating = false;
                self.eq_running = false;
                self.lyrics_motion_running = false;
                self.notice = None;
                self.hovered = false;
                self.lyrics_pinned = false;
                self.dismissed = false;
                self.drag_over = false;
                self.thumb = None;
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            } else {
                // State moved on while hidden.
                self.media = media::current();
                self.pomodoro = pomodoro_state();
                self.status = services::status();
                self.privacy = privacy::current();
                self.size = {
                    let (w, h) = self.target();
                    (w, h)
                };
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.schedule();
            }
        }
        true
    }

    fn model_changed(&mut self) -> bool {
        if self.suspended {
            return false;
        }
        let previous_track = self.media.as_ref().map(|m| (&m.title, &m.artist, &m.album));
        let latest = media::current();
        if previous_track != latest.as_ref().map(|m| (&m.title, &m.artist, &m.album)) { self.lyrics_scroll = 0; }
        self.media = latest;
        self.pomodoro = pomodoro_state();
        let status = services::status();
        let sensors = privacy::current();
        let level_notice = notice_for(&self.status, &status).filter(|_| !services::own_change_recent());
        let notice = level_notice.or_else(|| privacy_notice(self.privacy, sensors));
        if self.notices
            && !self.hovered
            && let Some(notice) = notice
        {
            self.show_notice(notice);
        }
        self.privacy = sensors;
        self.status = status;
        self.animate();
        self.schedule();
        true
    }

    fn command(&mut self, id: usize) -> bool {
        match id {
            CMD_LYRICS_CHANGED => return !self.suspended && self.hovered && self.tab == Tab::Lyrics,
            CMD_REFRESH_APPEARANCE => {
                let config = crate::model::config::load().island;
                let tabs = configured_tabs(&config);
                if self.tabs != tabs { self.tab = tabs[0]; }
                self.tabs = tabs;
                self.style = config.style;
                self.notch_width = config.notch_width();
                self.hot = None;
                self.animate();
                return true;
            }
            island_drag::DRAG_ENTER => {
                self.drag_over = true;
                self.hovered = true;
                self.tab = Tab::Files;
                self.animate();
                self.schedule();
                return true;
            }
            island_drag::DRAG_LEAVE => {
                self.drag_over = false;
                unsafe { SetTimer(Some(self.hwnd), TIMER_LEAVE, LEAVE_DELAY_MS, None); }
                return true;
            }
            island_drag::DRAG_DROP => {
                self.drag_over = false;
                island_files::accept_pending();
                self.tab = Tab::Files;
                self.file_scroll = 0;
                self.hovered = true;
                self.animate();
                notify_views();
                return true;
            }
            CMD_TIMER_DONE => {
                if !self.notices || self.hovered || self.suspended {
                    shared(|s| s.timer_shown = false);
                    return false;
                }
                let text = shared(|s| s.timer_text.clone()).unwrap_or_default();
                self.show_notice(Notice { glyph: GLYPH_TIMER, text, level: None, visual: NoticeVisual::Standard });
                unsafe { SetTimer(Some(self.hwnd), TIMER_NOTICE, SHOW_MS, None) };
                self.animate();
                return false;
            }
            CMD_WORK_DONE | CMD_BREAK_DONE => {}
            _ => return false,
        }
        if self.notices {
            let text = if id == CMD_WORK_DONE { "Focus done, take a break" } else { "Break over" };
            self.show_notice(Notice { glyph: GLYPH_TIMER, text: text.into(), level: None, visual: NoticeVisual::Standard });
            self.animate();
        }
        false
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.dismissed { return false; }
        unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE); }
        if let Some((index, ox, oy)) = self.file_pressed
            && ((x - ox).abs() > 6.0*self.scale || (y - oy).abs() > 6.0*self.scale) {
                self.file_pressed = None;
                unsafe { if GetCapture() == self.hwnd { let _ = ReleaseCapture(); } }
                if let Some(path) = island_files::list().get(index).cloned() { island_drag::drag_file(self.hwnd, path); }
                return true;
            }
        let hot = self.hot_at(x, y);
        let hover_changed = !std::mem::replace(&mut self.hovered, true);
        if hover_changed {
            self.raise();
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_NOTICE);
            }
            self.notice = None;
            self.animate();
            self.schedule();
        }
        std::mem::replace(&mut self.hot, hot) != hot
    }

    fn mouse_leave(&mut self) -> bool {
        // Posted test input has no real pointer, so Windows reports a leave at once.
        if cfg!(debug_assertions) && std::env::var_os("WDOCK_TEST_INPUT").is_some() {
            return false;
        }
        self.hot = None;
        if unsafe { GetCapture() } != self.hwnd { self.file_pressed = None; }
        // Resizing the window and moving through the space around the rounded
        // corners can briefly produce WM_MOUSELEAVE during expansion.
        unsafe { SetTimer(Some(self.hwnd), TIMER_LEAVE, LEAVE_DELAY_MS, None); }
        true
    }

    fn mouse_down(&mut self, x: f32, y: f32, button: Button) -> bool {
        if button != Button::Left {
            return false;
        }
        match self.hot_at(x, y) {
            Some(Hot::Tab(i)) => {
                self.tab = self.tabs[i];
                if self.tab != Tab::Lyrics { self.lyrics_pinned = false; unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_PIN_TOP); } }
                self.hot = None;
                self.thumb = None;
                self.schedule();
                return true;
            }
            Some(Hot::PinLyrics) => {
                self.lyrics_pinned = !self.lyrics_pinned;
                unsafe {
                    if self.lyrics_pinned { SetTimer(Some(self.hwnd), TIMER_PIN_TOP, 1000, None); }
                    else { let _ = KillTimer(Some(self.hwnd), TIMER_PIN_TOP); }
                }
                if self.lyrics_pinned { self.raise(); }
                return true;
            }
            Some(Hot::Bookmarks) => { popup::toggle_bookmarks(self.frame().unwrap_or(self.monitor), self.scale); return true; }
            Some(Hot::Clipboard) => { popup::toggle_clipboard(self.frame().unwrap_or(self.monitor), self.scale); return true; }
            Some(Hot::File(i)) => { self.file_pressed = Some((i, x, y)); unsafe { SetCapture(self.hwnd); } return false; }
            Some(Hot::RemoveFile(i)) => {
                island_files::remove(i);
                self.file_scroll = self.file_scroll.min(island_files::list().len().saturating_sub(4));
                notify_views();
                return true;
            }
            Some(Hot::Prev) => media::send(Command::Previous),
            Some(Hot::Play) => media::send(Command::PlayPause),
            Some(Hot::Next) => media::send(Command::Next),
            Some(Hot::Seek) => {
                if let Some(m) = &self.media {
                    let bar = self.panel.bar;
                    let fraction = ((x - bar.left) / (bar.right - bar.left)).clamp(0.0, 1.0);
                    media::send(Command::Seek((fraction * m.length_ms as f32) as u64));
                }
            }
            Some(Hot::Toggle) => pomodoro_act(|p, now| p.toggle(now)),
            Some(Hot::Reset) => pomodoro_act(|p, _| p.reset()),
            Some(Hot::Label) => pomodoro_act(|p, _| p.select(if p.phase() == Phase::Work { Phase::Break } else { Phase::Work })),
            Some(Hot::Dec) => pomodoro_act(|p, _| {
                p.step(false);
            }),
            Some(Hot::Inc) => pomodoro_act(|p, _| {
                p.step(true);
            }),
            None => {}
        }
        false
    }

    fn mouse_up(&mut self, x: f32, y: f32, button: Button) -> bool {
        let pressed = self.file_pressed.take();
        if pressed.is_some() { unsafe { if GetCapture() == self.hwnd { let _ = ReleaseCapture(); } } }
        if button == Button::Left && let Some((index, _, _)) = pressed
            && self.hot_at(x, y) == Some(Hot::File(index))
            && let Some(path) = island_files::list().get(index) {
                crate::platform::launch::open(&path.to_string_lossy());
        }
        false
    }

    fn wheel(&mut self, _x: f32, y: f32, delta: i16) -> bool {
        if self.dismissed && delta < 0 {
            self.dismissed = false;
            self.hovered = true;
            self.animate();
            self.schedule();
            return true;
        }
        if self.expanded() && y < 36.0 * self.scale && delta > 0 {
            self.dismissed = true;
            self.hovered = false;
            self.lyrics_pinned = false;
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_PIN_TOP); }
            self.hot = None;
            self.animate();
            self.schedule();
            return true;
        }

        if self.tab != Tab::Files { return false; }
        let max = island_files::list().len().saturating_sub(4);
        let next = if delta > 0 { self.file_scroll.saturating_sub(1) } else { (self.file_scroll + 1).min(max) };
        std::mem::replace(&mut self.file_scroll, next) != next
    }

    fn horizontal_wheel(&mut self, _x: f32, _y: f32, delta: i16) -> bool {
        if !self.expanded() || self.tabs.len() < 2 || delta == 0 { return false; }
        let steps = wheel_step(&mut self.horizontal_wheel_remainder, delta);
        if steps == 0 { return false; }
        let index = self.tabs.iter().position(|&tab| tab == self.tab).unwrap_or(0);
        let next = (index as i32 + steps).clamp(0, self.tabs.len() as i32 - 1) as usize;
        if next == index { return false; }
        self.tab = self.tabs[next];
        if self.tab != Tab::Lyrics { self.lyrics_pinned = false; unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_PIN_TOP); } }
        self.hot = None;
        self.thumb = None;
        self.schedule();
        true
    }

    fn timer(&mut self, id: usize) -> bool {
        match id {
            TIMER_PIN_TOP => { if self.lyrics_pinned { self.raise(); } return false; }
            TIMER_LEAVE => {
                if self.drag_over { return false; }
                if self.lyrics_pinned && self.tab == Tab::Lyrics {
                    unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE); }
                    return false;
                }
                let mut point = POINT::default();
                if !self.dismissed && unsafe { GetCursorPos(&mut point) }.is_ok() && in_hover_area(self.monitor, self.scale, self.bar_height, point) {
                    return false;
                }
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_LEAVE); }
                self.dismissed = false;
                self.hovered = false;
                self.hot = None;
                self.animate();
                self.schedule();
                return true;
            }
            TIMER_ANIMATE => return self.step(),
            TIMER_NOTICE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_NOTICE);
                }
                self.notice = None;
                self.animate();
                self.schedule();
                return true;
            }
            TIMER_EQ => {
                self.eq_step = self.eq_step.wrapping_add(1);
                return true;
            }
            TIMER_LYRICS_MOTION => return self.lyrics_motion_running,
            TIMER_TICK => {
                // One-shot: re-armed below if still needed.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_TICK);
                }
                self.pomodoro = pomodoro_state();
                self.schedule();
                return self.hovered || self.pomodoro.is_active();
            }
            _ => {}
        }
        false
    }

    fn paint(&mut self, cx: &PaintCx) {
        let s = cx.scale;
        if self.formats.is_none() {
            self.formats = build_formats(cx);
        }
        let (w, h) = (cx.width, cx.height);
        // From this content's own compact width, so a pill at rest is fully opaque.
        let e = expansion_from(w, self.compact().0, s);
        let radius = (h / 2.0).min(lerp(h / 2.0, EXPANDED_RADIUS * s, e));

        let pill = rect(0.0, 0.0, w, h);
        if let Ok(brush) = cx.gfx.brush(rgba(0, 0, 0, 1.0)) {
            unsafe { cx.dc.FillRoundedRectangle(&rounded(pill, radius), &brush) };
            if self.style == IslandStyle::Notch {
                unsafe { cx.dc.FillRectangle(&rect(0.0, 0.0, w, radius), &brush) };
            }
        }
        if self.style == IslandStyle::Island && let Ok(brush) = cx.gfx.brush(rgba(255, 255, 255, 0.06)) {
            unsafe { cx.dc.DrawRoundedRectangle(&rounded(rect(0.5, 0.5, w - 0.5, h - 0.5), radius), &brush, 1.0, None) };
        }

        let Some(formats) = self.formats.take() else {
            return;
        };
        self.eq_at = None;
        let small_alpha = 1.0 - ramp(e, 0.0, 0.45);
        let panel_alpha = ramp(e, 0.6, 1.0);
        if small_alpha > 0.0 {
            match self.notice.clone() {
                Some(notice) if !self.hovered => self.paint_notice(cx, &formats, &notice, small_alpha),
                _ => self.paint_compact(cx, &formats, small_alpha),
            }
        }
        if panel_alpha > 0.0 {
            self.paint_tabs(cx, &formats, panel_alpha);
            match self.tab {
                Tab::Media => self.paint_panel(cx, &formats, panel_alpha),
                Tab::Files => self.paint_files(cx, &formats, panel_alpha),
                Tab::Lyrics => self.paint_lyrics(cx, &formats, panel_alpha),
            }
        }
        self.sync_eq_layer(cx);
        self.sync_thumbnail(if self.tab == Tab::Media { panel_alpha } else { 0.0 });
        self.formats = Some(formats);
    }
}
