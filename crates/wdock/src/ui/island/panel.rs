//! The expanded panel: the tab row, the Media tab (track, week, Pomodoro) and
//! the Files tab.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::layout::{file_rect, files_action_rect, tab_rect};
use super::state::now_ms;
use super::style::{CONTROL, DIM, Formats, SURFACE, TAB_SELECTED, TEXT, phase_color, with_alpha};
use super::{GLYPH_MUSIC, Hot, Island, Tab};
use crate::model::island_files;
use crate::model::pomodoro::{self, Phase};
use crate::ui::bar::PaintCx;
use crate::ui::gfx::{rect, rgba, rounded};
use crate::ui::text;

const GLYPH_PREV: &str = "\u{E892}";
const GLYPH_NEXT: &str = "\u{E893}";
const GLYPH_PLAY: &str = "\u{E768}";
const GLYPH_PAUSE: &str = "\u{E769}";
const GLYPH_RESET: &str = "\u{E777}";

impl Island {
    fn paint_week(&self, cx: &PaintCx, formats: &Formats, alpha: f32) {
        use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SABBREVDAYNAME1, LOCALE_SABBREVMONTHNAME1};
        use windows::Win32::System::SystemInformation::GetLocalTime;
        use windows::core::PCWSTR;
        use crate::model::calendar::{Date, month_grid};

        static NAMES: OnceLock<([String; 7], [String; 12])> = OnceLock::new();
        let names = NAMES.get_or_init(|| {
            let get = |kind| {
                let mut buf = [0u16; 64];
                let len = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buf)) };
                String::from_utf16_lossy(&buf[..len.saturating_sub(1) as usize])
            };
            (std::array::from_fn(|i| get(LOCALE_SABBREVDAYNAME1 + i as u32)),
             std::array::from_fn(|i| get(LOCALE_SABBREVMONTHNAME1 + i as u32)))
        });
        let now = unsafe { GetLocalTime() };
        let today = Date::new(now.wYear.into(), now.wMonth.into(), now.wDay.into());
        let days = month_grid(today.year, today.month, 1);
        let Some(index) = days.iter().position(|(day, _)| *day == today) else { return; };
        let s = cx.scale;
        let header = format!("{}  {}", names.1[(today.month - 1) as usize], today.year);
        text::draw(cx, &header, &formats.title, rect(409.0*s, 54.0*s, 664.0*s, 78.0*s), with_alpha(TEXT, alpha));
        for i in 0..7 {
            let (day, _) = days[(index / 7) * 7 + i];
            let left = (409.0 + i as f32 * 36.0) * s;
            let top = 86.0 * s;
            let cell = rect(left, top, left + 32.0*s, 145.0*s);
            if day == today && let Ok(brush) = cx.gfx.brush(with_alpha(rgba(10, 132, 255, 0.28), alpha)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(cell, 10.0*s), &brush) };
            }
            text::draw(cx, &names.0[i], &formats.small_center, rect(left, top + 4.0*s, left + 32.0*s, top + 24.0*s), with_alpha(DIM, alpha));
            text::draw(cx, &day.day.to_string(), &formats.time, rect(left, top + 25.0*s, left + 32.0*s, top + 54.0*s), with_alpha(if day == today { TEXT } else { DIM }, alpha));
        }
        text::draw(cx, "Calendar events not connected", &formats.artist, rect(409.0*s, 164.0*s, 664.0*s, 190.0*s), with_alpha(DIM, alpha));
    }

    pub(super) fn paint_tabs(&self, cx: &PaintCx, formats: &Formats, alpha: f32) {
        for (i, tab) in self.tabs.iter().copied().enumerate() {
            let (label, glyph) = match tab {
                Tab::Media => ("Media", GLYPH_MUSIC),
                Tab::Files => ("Files", "\u{E8B7}"),
                Tab::Lyrics => ("Lyrics", "\u{E8D2}"),
            };
            let r = tab_rect(i, cx.scale);
            if (self.tab == tab || self.hot == Some(Hot::Tab(i)))
                && let Ok(brush) = cx.gfx.brush(with_alpha(if self.tab == tab { TAB_SELECTED } else { SURFACE }, alpha)) {
                    unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 9.0 * cx.scale), &brush) };
                }
            let color = with_alpha(if self.tab == tab { TEXT } else { DIM }, alpha);
            text::draw(cx, glyph, &formats.icon_small, rect(r.left + 8.0*cx.scale, r.top, r.left + 25.0*cx.scale, r.bottom), color);
            text::draw(cx, label, &formats.tab, rect(r.left + 28.0*cx.scale, r.top, r.right - 4.0*cx.scale, r.bottom), color);
        }
    }

    pub(super) fn paint_files(&self, cx: &PaintCx, formats: &Formats, alpha: f32) {
        let s = cx.scale;
        let paths = island_files::list();
        for (i, label, hot) in [(0, "Manage bookmarks", Hot::Bookmarks), (1, "Clipboard history", Hot::Clipboard)] {
            let r = files_action_rect(i, s);
            if let Ok(brush) = cx.gfx.brush(with_alpha(if self.hot == Some(hot) { TAB_SELECTED } else { SURFACE }, alpha)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 8.0*s), &brush) };
            }
            text::draw(cx, label, &formats.small, rect(r.left+12.0*s,r.top,r.right-8.0*s,r.bottom), with_alpha(TEXT,alpha));
        }
        if paths.is_empty() {
            text::draw(cx, "Drop files here to keep them close", &formats.artist,
                rect(22.0*s, 58.0*s, 378.0*s, 105.0*s), with_alpha(DIM, alpha));
            text::draw(cx, "Files stay in their original location", &formats.small,
                rect(22.0*s, 103.0*s, 378.0*s, 128.0*s), with_alpha(DIM, alpha));
            return;
        }
        for (row, index) in (self.file_scroll..paths.len()).take(4).enumerate() {
            let r = file_rect(row, s);
            if let Ok(brush) = cx.gfx.brush(with_alpha(if self.hot == Some(Hot::File(index)) { TAB_SELECTED } else { SURFACE }, alpha)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 9.0*s), &brush) };
            }
            let name = paths[index].file_name().unwrap_or(paths[index].as_os_str()).to_string_lossy();
            text::draw(cx, &name, &formats.artist, rect(r.left + 10.0*s, r.top, r.right - 38.0*s, r.bottom), with_alpha(TEXT, alpha));
            let close = rect(r.right - 30.0*s, r.top, r.right, r.bottom);
            text::draw(cx, "×", &formats.time, close, with_alpha(if self.hot == Some(Hot::RemoveFile(index)) { TEXT } else { DIM }, alpha));
        }
        if paths.len() > 4 {
            text::draw(cx, &format!("{} files · scroll for more", paths.len()), &formats.small,
                rect(20.0*s, 184.0*s, 380.0*s, 198.0*s), with_alpha(DIM, alpha));
        }
    }

    pub(super) fn paint_panel(&mut self, cx: &PaintCx, formats: &Formats, alpha: f32) {
        let s = cx.scale;
        let mut p = self.panel;
        if let Some(art) = self.media.as_ref().filter(|m| !m.art_is_icon).and_then(|m| m.art.as_ref()) {
            let ratio = art.width as f32 / art.height.max(1) as f32;
            let width = (90.0 * ratio).min(124.0);
            let height = (width / ratio).min(90.0);
            p.art = rect(16.0 * s, (56.0 + (90.0 - height) / 2.0) * s, (16.0 + width) * s, (56.0 + (90.0 + height) / 2.0) * s);
            p.title.left = p.art.right + 12.0 * s;
            p.artist.left = p.title.left;
        }
        let media = self.media.clone();
        let now = now_ms();

        // Row 1: cover and track.
        self.paint_art(cx, formats, p.art, 10.0 * s, alpha);
        self.paint_week(cx, formats, alpha);
        match &media {
            Some(m) => {
                let artist = if m.artist.is_empty() { m.album.as_str() } else { m.artist.as_str() };
                text::draw(cx, &m.title, &formats.title, p.title, with_alpha(TEXT, alpha));
                text::draw(cx, artist, &formats.artist, p.artist, with_alpha(DIM, alpha));
            }
            None => text::draw(cx, "Nothing playing", &formats.artist, rect(p.title.left, p.art.top, p.title.right, p.art.bottom), with_alpha(DIM, alpha)),
        }

        // Row 2: progress.
        if let Some(m) = media.as_ref().filter(|m| m.has_timeline()) {
            let fraction = (m.position_now() as f32 / m.length_ms as f32).clamp(0.0, 1.0);
            let r = p.bar;
            if let Ok(brush) = cx.gfx.brush(with_alpha(CONTROL, alpha)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 2.0 * s), &brush) };
            }
            if let Ok(brush) = cx.gfx.brush(with_alpha(TEXT, alpha)) {
                let fill = rect(r.left, r.top, r.left + (r.right - r.left) * fraction, r.bottom);
                unsafe { cx.dc.FillRoundedRectangle(&rounded(fill, 2.0 * s), &brush) };
            }
            text::draw(cx, &pomodoro::clock(m.position_now()), &formats.small, p.elapsed, with_alpha(DIM, alpha));
            text::draw(cx, &pomodoro::clock(m.length_ms), &formats.small_right, p.length, with_alpha(DIM, alpha));
        }

        // Keep playback centred and give the timer its own quieter surface.
        if let Ok(brush) = cx.gfx.brush(with_alpha(SURFACE, alpha)) {
            let timer_card = rect(16.0 * s, p.phase.top - 3.0 * s, 384.0 * s, p.phase.bottom + 3.0 * s);
            unsafe { cx.dc.FillRoundedRectangle(&rounded(timer_card, 12.0 * s), &brush) };
        }
        if let Ok(brush) = cx.gfx.brush(with_alpha(SURFACE, alpha)) {
            unsafe { cx.dc.FillRoundedRectangle(&rounded(p.play, 12.0 * s), &brush) };
        }
        let button = |this: &Self, r: D2D_RECT_F, hot: Hot, glyph: &str, enabled: bool| {
            let color = if enabled { TEXT } else { rgba(255, 255, 255, 0.25) };
            if enabled && this.hot == Some(hot)
                && let Ok(brush) = cx.gfx.brush(with_alpha(CONTROL, alpha)) {
                    unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 8.0 * s), &brush) };
                }
            text::draw(cx, glyph, &formats.icon, r, with_alpha(color, alpha));
        };
        let m = media.as_ref();
        let playing = m.is_some_and(|m| m.playing);
        button(self, p.prev, Hot::Prev, GLYPH_PREV, m.is_some_and(|m| m.can_prev));
        button(self, p.play, Hot::Play, if playing { GLYPH_PAUSE } else { GLYPH_PLAY }, m.is_some_and(|m| m.can_play_pause));
        button(self, p.next, Hot::Next, GLYPH_NEXT, m.is_some_and(|m| m.can_next));

        let phase = self.pomodoro.phase();
        let label = if phase == Phase::Work { "Focus" } else { "Break" };
        let idle = !self.pomodoro.is_active();
        let color = phase_color(phase);
        let hover = |hot: Hot, r: D2D_RECT_F| {
            if idle
                && self.hot == Some(hot)
                && let Ok(brush) = cx.gfx.brush(with_alpha(CONTROL, alpha))
            {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 8.0 * s), &brush) };
            }
        };
        hover(Hot::Label, p.phase);
        text::draw(cx, label, &formats.small, p.phase, with_alpha(color, alpha));
        for (hot, r, glyph) in [(Hot::Dec, p.dec, "−"), (Hot::Inc, p.inc, "+")] {
            hover(hot, r);
            text::draw(cx, glyph, &formats.time, r, with_alpha(if idle { TEXT } else { rgba(255, 255, 255, 0.2) }, alpha));
        }
        text::draw(cx, &pomodoro::clock(self.pomodoro.remaining_ms(now)), &formats.time, p.time, with_alpha(TEXT, alpha));
        let toggle = if self.pomodoro.is_running() { GLYPH_PAUSE } else { GLYPH_PLAY };
        button(self, p.toggle, Hot::Toggle, toggle, true);
        button(self, p.reset, Hot::Reset, GLYPH_RESET, self.pomodoro.is_active());
    }
}
