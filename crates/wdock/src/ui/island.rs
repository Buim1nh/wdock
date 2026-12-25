//! Dynamic Island: a black pill at the top centre of a monitor, sitting on
//! the top bar. Idle it is a small capsule; with music playing it shows the
//! cover and an equalizer, with a Pomodoro running the time left. Pointing at
//! it expands it into a panel with the media controls and the timer, and
//! system changes (volume, brightness, charging, network, audio device) make
//! it briefly announce them.
//!
//! The window is resized with its content (see `View::frame`), so the empty
//! area around a small pill never intercepts clicks. Frames are drawn only
//! while something moves: the size animation, the equalizer, and one-shot
//! ticks for the progress bar and the countdown.

mod art;
mod compact;
mod layout;
mod lyrics;
mod notice;
mod panel;
mod state;
mod style;
mod view;

use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, KillTimer, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowPos,
};
use windows::core::Result;

use crate::model::config::{IslandConfig, IslandStyle};
use crate::model::island_files;
use crate::model::pomodoro::{self, Pomodoro};
use crate::platform::monitors::Monitor;
use crate::services::media::{self, Media};
use crate::services::privacy::{self, Sensors};
use crate::services::{self, SystemStatus};
use crate::ui::backdrop::Corners;
use crate::ui::bar::{self, BarSpec};
use crate::ui::eq_layer::EqLayer;
use crate::ui::gfx::{Gfx, rect};
use crate::ui::theme::Theme;
use crate::ui::thumbs::Thumbnail;

use layout::{
    Content, EXPANDED, NOTICE, PanelLayout, approach, compact_size, contains, dots_width, expansion_from, file_rect,
    files_action_rect, frame_rect, tab_rect,
};
use lyrics::LyricMotion;
use notice::{Notice, NoticeVisual};
use state::{SHARED, now_ms, pomodoro_state};
use style::Formats;

pub(crate) use state::notify_views;
pub use state::{configure, lyrics_changed, media_changed, pomodoro_due, refresh_appearance, shutdown, timer_done};

/// Every module of the island logs under this one name.
const LOG_TARGET: &str = module_path!();

const TIMER_ANIMATE: usize = 1;
const TIMER_NOTICE: usize = 2;
const TIMER_TICK: usize = 3;
const TIMER_EQ: usize = 4;
const TIMER_LEAVE: usize = 5;
const TIMER_LYRICS_MOTION: usize = 6;
const TIMER_PIN_TOP: usize = 7;

const FRAME_MS: u32 = 15;
const EQ_MS: u32 = 150;
const NOTICE_MS: u32 = 2000;
const LEAVE_DELAY_MS: u32 = 200;

const GLYPH_MUSIC: &str = "\u{E8D6}";
const GLYPH_TIMER: &str = "\u{E916}";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hot {
    PinLyrics,
    Prev,
    Play,
    Next,
    Seek,
    Toggle,
    Reset,
    Label,
    Dec,
    Inc,
    Tab(usize),
    File(usize),
    RemoveFile(usize),
    Bookmarks,
    Clipboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab { Media, Files, Lyrics }

fn configured_tabs(config: &IslandConfig) -> Vec<Tab> {
    let enabled = |tab| match tab { Tab::Media | Tab::Lyrics => true, Tab::Files => config.file_shelf };
    let mut tabs = Vec::new();
    for name in &config.widget_order {
        let tab = match name.as_str() { "media" => Tab::Media, "files" => Tab::Files, _ => continue };
        if enabled(tab) && !tabs.contains(&tab) { tabs.push(tab); }
    }
    for tab in [Tab::Media, Tab::Files, Tab::Lyrics] {
        if enabled(tab) && !tabs.contains(&tab) { tabs.push(tab); }
    }
    tabs
}

pub struct Island {
    hwnd: HWND,
    monitor: RECT,
    scale: f32,
    bar_height: f32,
    style: IslandStyle,
    notch_width: f32,
    /// Current window size in pixels.
    size: (f32, f32),
    animating: bool,
    hovered: bool,
    lyrics_pinned: bool,
    dismissed: bool,
    horizontal_wheel_remainder: i32,
    suspended: bool,
    notices: bool,
    animate_eq: bool,
    media: Option<Media>,
    pomodoro: Pomodoro,
    status: SystemStatus,
    privacy: Sensors,
    notice: Option<Notice>,
    art: Option<(u64, ID2D1Bitmap1)>,
    app_icon: Option<(u64, ID2D1Bitmap1)>,
    lyrics_background: Option<(u64, ID2D1Bitmap1)>,
    lyrics_background_previous: Option<ID2D1Bitmap1>,
    lyrics_background_changed: Option<Instant>,
    lyrics_background_track: String,
    lyrics_background_motion: bool,
    lyrics_warp_source: Vec<u8>,
    lyrics_warp_time: f32,
    lyrics_warp_frame: Option<Instant>,
    /// Live preview of the playing window, shown in the cover's place while
    /// expanded when the source set no cover; keyed by the track title.
    thumb: Option<(String, Option<Thumbnail>)>,
    eq_step: u32,
    eq_running: bool,
    lyrics_motion_running: bool,
    lyric_motion: LyricMotion,
    /// The composition-animated equalizer; `Err` once it failed to build, so
    /// the island falls back to repainting on a timer.
    eq_layer: Option<std::result::Result<EqLayer, ()>>,
    /// Where this paint wants the animated bars (left, middle), if anywhere.
    eq_at: Option<(f32, f32)>,
    formats: Option<Formats>,
    panel: PanelLayout,
    hot: Option<Hot>,
    tab: Tab,
    tabs: Vec<Tab>,
    file_shelf: bool,
    file_scroll: usize,
    lyrics_scroll: usize,
    file_pressed: Option<(usize, f32, f32)>,
    drop_registered: bool,
    drag_over: bool,
}

pub fn create(gfx: &Rc<Gfx>, theme: &Rc<Theme>, config: &IslandConfig, monitor: &Monitor, bar_height: f32) -> Result<HWND> {
    let mut island = Island {
        hwnd: HWND::default(),
        monitor: monitor.rect,
        scale: monitor.scale,
        bar_height,
        style: config.style,
        notch_width: config.notch_width(),
        size: (0.0, 0.0),
        animating: false,
        hovered: false,
        lyrics_pinned: false,
        dismissed: false,
        horizontal_wheel_remainder: 0,
        suspended: false,
        notices: config.notices,
        animate_eq: config.animate_equalizer,
        media: media::current(),
        pomodoro: pomodoro_state(),
        status: services::status(),
        privacy: privacy::current(),
        notice: None,
        art: None,
        app_icon: None,
        lyrics_background: None,
        lyrics_background_previous: None,
        lyrics_background_changed: None,
        lyrics_background_track: String::new(),
        lyrics_background_motion: config.lyrics_background_motion,
        lyrics_warp_source: Vec::new(),
        lyrics_warp_time: 0.0,
        lyrics_warp_frame: None,
        thumb: None,
        eq_step: 0,
        eq_running: false,
        lyrics_motion_running: false,
        lyric_motion: LyricMotion::default(),
        eq_layer: None,
        eq_at: None,
        formats: None,
        panel: PanelLayout::new(monitor.scale),
        hot: None,
        tab: configured_tabs(config)[0],
        tabs: configured_tabs(config),
        file_shelf: config.file_shelf,
        file_scroll: 0,
        lyrics_scroll: 0,
        file_pressed: None,
        drop_registered: false,
        drag_over: false,
    };
    let size = {
        let (w, h) = island.compact();
        (w * monitor.scale, h * monitor.scale)
    };
    island.size = size;
    let mut rect = frame_rect(monitor.rect, size, monitor.scale, bar_height);
    if island.style == IslandStyle::Notch { rect.bottom -= rect.top - monitor.rect.top; rect.top = monitor.rect.top; }
    let spec = BarSpec { rect, scale: monitor.scale, corners: Corners::None, activate: false };
    bar::create(gfx.clone(), theme.clone(), spec, Box::new(island))
}

impl Island {
    fn content(&self) -> Content {
        let timer = self.pomodoro.is_active();
        if self.media.is_some() {
            Content::Media { timer }
        } else if timer {
            Content::Timer
        } else {
            Content::Idle
        }
    }

    /// The compact size in DIPs: the content plus a dot per sensor in use.
    fn compact(&self) -> (f32, f32) {
        let (w, h) = compact_size(self.content());
        let bar_px = (self.bar_height * self.scale).round();
        let content = crate::ui::topbar::content_height(bar_px, self.scale) / self.scale.max(0.01);
        let width = w + dots_width(self.privacy);
        (if self.style == IslandStyle::Notch { width.max(self.notch_width) } else { width }, h.min(content.max(1.0)))
    }

    /// The size the pill is heading for, in pixels.
    fn target(&self) -> (f32, f32) {
        let (w, h) = if self.hovered {
            EXPANDED
        } else if let Some(notice) = &self.notice {
            let width = if matches!(notice.visual, NoticeVisual::Power(_)) { 220.0 } else { NOTICE.0 };
            (width.max(self.compact().0), NOTICE.1)
        } else {
            self.compact()
        };
        (w * self.scale, h * self.scale)
    }

    fn animate(&mut self) {
        if !self.animating && !self.suspended && self.size != self.target() {
            self.animating = true;
            unsafe { SetTimer(Some(self.hwnd), TIMER_ANIMATE, FRAME_MS, None) };
        }
    }

    fn raise(&self) {
        if !self.suspended {
            unsafe { let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        }
    }

    fn step(&mut self) -> bool {
        let (tw, th) = self.target();
        let done_w = approach(&mut self.size.0, tw);
        let done_h = approach(&mut self.size.1, th);
        if done_w && done_h {
            self.animating = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIMATE);
            }
            self.schedule();
        }
        true
    }

    fn expanded(&self) -> bool {
        self.hovered && expansion_from(self.size.0, self.compact().0, self.scale) > 0.9
    }

    /// Whether the equalizer should be moving.
    fn wants_eq(&self) -> bool {
        // Only the fallback needs a timer; the composition layer animates itself.
        self.animate_eq
            && matches!(self.eq_layer, Some(Err(())))
            && !self.suspended
            && !self.hovered
            && self.notice.is_none()
            && self.media.as_ref().is_some_and(|m| m.playing)
    }

    /// Arms the one-shot ticks the current state needs (progress, countdown,
    /// equalizer) and stops the ones it does not.
    fn schedule(&mut self) {
        let now = now_ms();
        let tick = if self.suspended {
            None
        } else if self.hovered {
            let media = self.media.as_ref().is_some_and(|m| m.playing && m.has_timeline());
            (media || self.pomodoro.is_running() || self.tab == Tab::Lyrics).then_some(1000)
        } else {
            // Compact: the countdown shows minutes only, so wake at the boundary.
            self.pomodoro.is_running().then(|| pomodoro::tick_delay(self.pomodoro.remaining_ms(now)))
        };
        unsafe {
            match tick {
                Some(ms) => {
                    SetTimer(Some(self.hwnd), TIMER_TICK, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_TICK);
                }
            }
        }
        let eq = self.wants_eq();
        if eq != self.eq_running {
            self.eq_running = eq;
            unsafe {
                if eq {
                    SetTimer(Some(self.hwnd), TIMER_EQ, EQ_MS, None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_EQ);
                }
            }
        }
        let motion = !self.suspended && self.hovered && self.tab == Tab::Lyrics && self.media.as_ref().is_some_and(|m| m.playing);
        if motion != self.lyrics_motion_running {
            self.lyrics_motion_running = motion;
            unsafe {
                if motion { SetTimer(Some(self.hwnd), TIMER_LYRICS_MOTION, 16, None); }
                else { let _ = KillTimer(Some(self.hwnd), TIMER_LYRICS_MOTION); }
            }
        }
    }

    fn show_notice(&mut self, notice: Notice) {
        if self.suspended {
            return;
        }
        // Waking up brings network and power notices; they must not replace a timer's.
        if notice.glyph != GLYPH_TIMER && self.notice.as_ref().is_some_and(|n| n.glyph == GLYPH_TIMER) {
            return;
        }
        self.notice = Some(notice);
        unsafe { SetTimer(Some(self.hwnd), TIMER_NOTICE, NOTICE_MS, None) };
    }

    fn hot_at(&self, x: f32, y: f32) -> Option<Hot> {
        if !self.expanded() {
            return None;
        }
        for i in 0..self.tabs.len() {
            if contains(tab_rect(i, self.scale), x, y) { return Some(Hot::Tab(i)); }
        }
        if self.tab == Tab::Files {
            if contains(files_action_rect(0, self.scale), x, y) { return Some(Hot::Bookmarks); }
            if contains(files_action_rect(1, self.scale), x, y) { return Some(Hot::Clipboard); }
            let files = island_files::list();
            for (row, index) in (self.file_scroll..files.len()).take(4).enumerate() {
                let r = file_rect(row, self.scale);
                if contains(rect(r.right - 30.0 * self.scale, r.top, r.right, r.bottom), x, y) { return Some(Hot::RemoveFile(index)); }
                if contains(r, x, y) { return Some(Hot::File(index)); }
            }
            return None;
        }
        if self.tab == Tab::Lyrics {
            return contains(rect(612.0*self.scale, 52.0*self.scale, 646.0*self.scale, 86.0*self.scale), x, y).then_some(Hot::PinLyrics);
        }
        let p = &self.panel;
        let media = self.media.as_ref();
        [
            (p.prev, Hot::Prev, media.is_some_and(|m| m.can_prev)),
            (p.play, Hot::Play, media.is_some_and(|m| m.can_play_pause)),
            (p.next, Hot::Next, media.is_some_and(|m| m.can_next)),
            (p.toggle, Hot::Toggle, true),
            (p.reset, Hot::Reset, self.pomodoro.is_active()),
            (p.phase, Hot::Label, !self.pomodoro.is_active()),
            (p.dec, Hot::Dec, !self.pomodoro.is_active()),
            (p.inc, Hot::Inc, !self.pomodoro.is_active()),
        ]
        .into_iter()
        .find(|&(r, _, enabled)| enabled && contains(r, x, y))
        .map(|(_, hot, _)| hot)
        .or_else(|| {
            let slop = 6.0 * self.scale;
            let bar = rect(p.bar.left, p.bar.top - slop, p.bar.right, p.bar.bottom + slop);
            (media.is_some_and(|m| m.can_seek && m.has_timeline()) && contains(bar, x, y)).then_some(Hot::Seek)
        })
    }
}

impl Drop for Island {
    fn drop(&mut self) {
        let hwnd = self.hwnd;
        SHARED.with(|shared| {
            if let Ok(mut shared) = shared.try_borrow_mut()
                && let Some(shared) = shared.as_mut()
            {
                shared.views.retain(|&v| v != hwnd);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_order_respects_toggles_and_ignores_duplicates() {
        let mut config = IslandConfig {
            widget_order: vec!["notes".into(), "files".into(), "notes".into(), "invalid".into()],
            ..Default::default()
        };
        assert_eq!(configured_tabs(&config), vec![Tab::Files, Tab::Media, Tab::Lyrics]);
        config.file_shelf = false;
        assert_eq!(configured_tabs(&config), vec![Tab::Media, Tab::Lyrics]);
    }
}
