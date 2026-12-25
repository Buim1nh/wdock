//! Spotlight-style launcher: a search field and up to eight results, centred
//! near the top of the monitor under the cursor. Type to search, arrows to
//! move, Enter to open, Esc to close. Sign out, restart and shut down need a
//! second Enter.
//!
//! Besides apps it answers calculations and unit conversions (Enter copies),
//! switches to open windows, opens typed URLs and paths, runs "> command"
//! lines like Win+R, finds files in the user's folders and recent items,
//! and offers a web search for anything typed. Ctrl+A selects the query,
//! Ctrl+C copies it, Ctrl+V pastes. `timer 25m tea` starts a timer and
//! `timer` alone lists the running ones.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, ID2D1Bitmap1};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_NEXT, VK_PRIOR, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::model::config::Backdrop;
use crate::model::search::{self, Candidate, Target, Tool};
use crate::model::windows::WindowModel;
use crate::model::{calc, quick, timers};
use crate::platform::{clipboard, clock, launch, wininfo};
use crate::platform::session::{self, SessionAction};
use crate::services::{self, apps_index, file_index};
use crate::ui::backdrop::DWM_CORNER_RADIUS;
use crate::ui::bar::{self, Button, PaintCx, View};
use crate::ui::gfx::{rect, rounded};
use crate::ui::glyphs;
use crate::ui::text;

const WIDTH: f32 = 620.0;
const PADDING: f32 = 8.0;
const FIELD: f32 = 52.0;
const ROW: f32 = 46.0;
/// A size icons ship as natively (16/24/32/48), so they stay crisp.
const ICON: f32 = 24.0;
const MAX_RESULTS: usize = 8;
/// Open windows listed at most, below the apps.
const MAX_WINDOWS: usize = 3;
/// Files listed at most, below apps and windows.
const MAX_FILES: usize = 3;
const TIMER_HINT: &str = "Timer: type 10m, 1h30, 90s, 25m tea or 15:30";
const TIMER_CARET: usize = 1;
const CARET_MS: u32 = 530;
/// The file listing finished: search again.
const CMD_FILES: usize = 1;
/// The icon helper wrote the missing icons to the disk cache.
const CMD_ICONS: usize = 7;
/// The clipboard text for Ctrl+V arrived.
const CMD_PASTE: usize = 2;

pub struct LauncherView {
    hwnd: HWND,
    monitor: RECT,
    scale: f32,
    query: String,
    results: Vec<Candidate>,
    selected: usize,
    hot: Option<usize>,
    caret: bool,
    armed: Option<SessionAction>,
    bitmaps: HashMap<String, ID2D1Bitmap1>,
    model: Option<Rc<RefCell<WindowModel>>>,
    /// Ctrl+A: the next key replaces the whole query.
    select_all: bool,
    paste: Arc<Mutex<Option<String>>>,
}

impl LauncherView {
    pub fn new(monitor: RECT, scale: f32, model: Option<Rc<RefCell<WindowModel>>>) -> Self {
        let mut view = Self {
            hwnd: HWND::default(),
            monitor,
            scale,
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            hot: None,
            caret: true,
            armed: None,
            bitmaps: HashMap::new(),
            model,
            select_all: false,
            paste: Arc::new(Mutex::new(None)),
        };
        view.update_results();
        view
    }

    fn update_results(&mut self) {
        self.search(false);
    }

    /// `keep` holds the selection on the same row (late results arriving).
    fn search(&mut self, keep: bool) {
        let query = self.query.trim().to_owned();
        let mut results = Vec::new();
        if let Some((program, args)) = quick::command(&query) {
            let name = if args.is_empty() { program.clone() } else { format!("{program} {args}") };
            results.push(Candidate { name, target: Target::Run(program, args) });
        } else if !query.starts_with('>') {
            let timer = timers::query(&query);
            match &timer {
                Some(timers::Query::Start(spec)) => {
                    results.push(Candidate { name: spec.name(), target: Target::Timer(timers::Action::Start(spec.clone())) });
                }
                // One row stays free for the web search.
                Some(timers::Query::List) => results.extend(services::timers::running().iter().take(MAX_RESULTS - 1)
                    .map(|t| Candidate { name: t.name(), target: Target::Timer(timers::Action::Cancel(t.id)) })),
                _ => {}
            }
            // Nothing to act on: explain, below any app that matches the text.
            let hint = timer.is_some() && results.is_empty();
            if let Some(answer) = calc::evaluate(&query) {
                results.push(Candidate { name: format!("= {}", answer.display), target: Target::Calc(answer.copy) });
            }
            if let Some(direct) = quick::direct(&query, |name| std::env::var(name).ok()) {
                let (quick::Direct::Url(target) | quick::Direct::Path(target)) = direct;
                results.push(Candidate { name: target.clone(), target: Target::Open(target) });
            }
            let windows = self.matching_windows(&query);
            let web = !query.is_empty();
            let room = MAX_RESULTS.saturating_sub(results.len() + windows.len() + usize::from(web) + usize::from(hint));
            let apps = apps_index::find(&query, room);
            let room = room.saturating_sub(apps.len()).min(MAX_FILES);
            results.extend(apps);
            results.extend(windows);
            results.extend(file_index::find(&query, room));
            if hint {
                results.push(Candidate { name: TIMER_HINT.into(), target: Target::Timer(timers::Action::Hint) });
            }
            if web {
                results.push(Candidate { name: format!("Search the web for \u{201C}{query}\u{201D}"), target: Target::Web(quick::web_search(&query)) });
            }
        }
        let previous = keep.then(|| self.results.get(self.selected).cloned()).flatten();
        self.results = results;
        self.selected = previous.and_then(|p| self.results.iter().position(|c| *c == p)).unwrap_or(0);
        self.hot = None;
        self.armed = None;
    }

    fn paste_clipboard(&mut self) {
        let slot = Arc::downgrade(&self.paste);
        let hwnd = self.hwnd.0 as usize;
        clipboard::read_text_async(move |text| {
            let (Some(slot), Some(text)) = (slot.upgrade(), text) else { return };
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(text);
            }
            bar::post_command(HWND(hwnd as *mut _), CMD_PASTE);
        });
    }

    /// Open windows whose title or app name matches well (a substring or better).
    fn matching_windows(&self, query: &str) -> Vec<Candidate> {
        let query = query.to_lowercase();
        let Some(model) = self.model.as_ref().filter(|_| query.chars().count() >= 2) else {
            return Vec::new();
        };
        let model = model.borrow();
        let mut scored: Vec<(i32, Candidate)> = model
            .all_windows()
            .into_iter()
            .filter_map(|hwnd| {
                let title = wininfo::title(hwnd);
                let app = model.window_app_name(hwnd);
                let by_title = search::score(&query, &title.to_lowercase());
                let by_app = search::score(&query, &app.to_lowercase()).map(|s| s - 100);
                let score = by_title.max(by_app).filter(|&s| s >= 300)?;
                let name = if title.is_empty() { app.to_owned() } else { title };
                Some((score, Candidate { name, target: Target::Window(hwnd.0 as isize) }))
            })
            .collect();
        // Stable: equally good matches stay most recent first.
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.into_iter().take(MAX_WINDOWS).map(|(_, c)| c).collect()
    }

    fn row_rect(&self, index: usize) -> D2D_RECT_F {
        let s = self.scale;
        let top = (PADDING + FIELD + 6.0 + index as f32 * ROW) * s;
        rect(PADDING * s, top, (WIDTH - PADDING) * s, top + ROW * s)
    }

    fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.results.len()).find(|&i| {
            let r = self.row_rect(i);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }

    fn activate(&mut self, index: usize) {
        let Some(candidate) = self.results.get(index).cloned() else {
            return;
        };
        if let Target::Session(action) = candidate.target
            && action.needs_confirmation() && self.armed != Some(action) {
                self.armed = Some(action);
                self.selected = index;
                return;
            }
        if let Target::Calc(text) = &candidate.target {
            if let Err(err) = clipboard::write_text(self.hwnd, text) {
                log::warn!("could not copy the result: {err}");
            }
            bar::close(self.hwnd);
            return;
        }
        if candidate.target == Target::Timer(timers::Action::Hint) {
            self.query = "timer ".into();
            self.select_all = false;
            self.update_results();
            return;
        }
        if !candidate.is_transient() {
            apps_index::record_launch(&candidate);
        }
        bar::close(self.hwnd);
        match &candidate.target {
            Target::App(target) | Target::Setting(target) | Target::Open(target) | Target::Web(target) | Target::File(target, _) => launch::open(target),
            Target::Run(program, args) => launch::run(program, args),
            Target::Window(hwnd) => {
                if let Some(model) = &self.model {
                    model.borrow_mut().focus(HWND(*hwnd as *mut _));
                }
            }
            Target::Timer(timers::Action::Start(spec)) => services::timers::start(spec),
            Target::Timer(timers::Action::Cancel(id)) => services::timers::cancel(*id),
            Target::Calc(_) | Target::Timer(timers::Action::Hint) => {}
            Target::Session(action) => session::perform(*action),
            Target::Tool(tool) => {
                let mid = (self.monitor.left + self.monitor.right) / 2;
                let top = self.monitor.top + (36.0 * self.scale).round() as i32;
                let anchor = RECT { left: mid, right: mid, top, bottom: top };
                match tool {
                    Tool::Bookmarks => crate::ui::popup::toggle_bookmarks(anchor, self.scale),
                    Tool::Clipboard => crate::ui::popup::toggle_clipboard(anchor, self.scale),
                }
            }
        }
    }

    fn subtitle(&self, candidate: &Candidate) -> String {
        match &candidate.target {
            Target::App(_) => "App".into(),
            Target::Setting(_) => "Settings".into(),
            Target::Session(action) if self.armed == Some(*action) => "Press Enter again to confirm".into(),
            Target::Session(_) => "System".into(),
            Target::Tool(Tool::Bookmarks) => "Saved files and folders".into(),
            Target::Tool(Tool::Clipboard) => "Text history \u{b7} kept in memory".into(),
            Target::Calc(_) => "Calculator \u{b7} Enter to copy".into(),
            Target::Window(hwnd) => {
                let app = self.model.as_ref().map(|m| m.borrow().window_app_name(HWND(*hwnd as *mut _)).to_owned()).unwrap_or_default();
                if app.is_empty() { "Switch to window".into() } else { format!("Switch to window \u{b7} {app}") }
            }
            Target::Open(target) if target.contains("://") || target.starts_with("mailto:") => "Open link".into(),
            Target::Open(_) => "Open".into(),
            Target::Run(..) => "Run command".into(),
            Target::Web(_) => "Google".into(),
            Target::Timer(timers::Action::Start(spec)) => spec.detail(clock::now(), clock::ZONE),
            Target::Timer(timers::Action::Cancel(id)) => services::timers::running().iter().find(|t| t.id == *id)
                .map_or_else(|| "Ended".into(), |t| t.detail(clock::now(), clock::ZONE)),
            Target::Timer(timers::Action::Hint) if services::timers::running().is_empty() => "No timers running".into(),
            Target::Timer(timers::Action::Hint) => "Type timer alone to list the running ones".into(),
            Target::File(path, folder) => {
                let kind = if *folder { "Folder" } else { "File" };
                let place = file_place(path);
                if place.is_empty() { kind.into() } else { format!("{kind} \u{b7} {place}") }
            }
        }
    }

    fn restart_caret(&mut self) {
        self.caret = true;
        unsafe { SetTimer(Some(self.hwnd), TIMER_CARET, CARET_MS, None) };
    }
}

/// Where a file result lives, shortened: the folder under the profile
/// ("Documents\\Reports"), or "Recent" for a recent item.
fn file_place(path: &str) -> String {
    let parent = std::path::Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if parent.to_lowercase().ends_with(r"\microsoft\windows\recent") {
        return "Recent".into();
    }
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    match parent.get(..profile.len()) {
        Some(head) if !profile.is_empty() && head.eq_ignore_ascii_case(&profile) => parent[profile.len()..].trim_start_matches('\\').to_owned(),
        _ => parent,
    }
}

fn session_glyph(action: SessionAction) -> &'static str {
    match action {
        SessionAction::Lock => glyphs::LOCK,
        SessionAction::Sleep => glyphs::SLEEP,
        SessionAction::SignOut => glyphs::SIGN_OUT,
        SessionAction::Restart | SessionAction::ReloadWdock => glyphs::RESTART,
        SessionAction::ShutDown => glyphs::POWER,
    }
}

impl View for LauncherView {
    fn attach(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        self.restart_caret();
        let target = hwnd.0 as usize;
        file_index::refresh(move || bar::post_command(HWND(target as *mut _), CMD_FILES));
    }

    fn destroy(&mut self) {
        file_index::release();
        crate::services::apps_index::release_icons();
    }

    fn command(&mut self, id: usize) -> bool {
        match id {
            CMD_ICONS => {
                apps_index::filled();
                true
            }
            CMD_FILES if !self.query.trim().is_empty() => {
                self.search(true);
                true
            }
            CMD_PASTE => {
                let Some(text) = self.paste.lock().ok().and_then(|mut slot| slot.take()) else { return false };
                if std::mem::take(&mut self.select_all) {
                    self.query.clear();
                }
                // One line: a pasted paragraph becomes a search, not several commands.
                self.query.extend(text.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(1024));
                self.update_results();
                self.restart_caret();
                true
            }
            _ => false,
        }
    }

    /// Centred horizontally, a fifth of the way down the monitor.
    fn frame(&self) -> Option<RECT> {
        let s = self.scale;
        let rows = self.results.len() as f32;
        let list = if rows > 0.0 { 6.0 + rows * ROW } else { 0.0 };
        let width = (WIDTH * s).round() as i32;
        let height = ((PADDING * 2.0 + FIELD + list) * s).round() as i32;
        let m = self.monitor;
        let left = m.left + (m.right - m.left - width) / 2;
        let top = m.top + (m.bottom - m.top) / 5;
        Some(RECT { left, top, right: left + width, bottom: top + height })
    }

    fn paint(&mut self, cx: &PaintCx) {
        let s = cx.scale;
        let theme = cx.theme;
        if theme.backdrop == Backdrop::Solid
            && let Ok(brush) = cx.gfx.brush(theme.solid_fill) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(rect(0.0, 0.0, cx.width, cx.height), DWM_CORNER_RADIUS * s), &brush) };
            }
        let format = |family, size: f32, weight, align| text::format_px(&cx.gfx.dwrite, family, size * s, weight, align, false);
        let (Ok(field), Ok(name), Ok(detail), Ok(icon), Ok(search_icon)) = (
            format(text::UI_FONT, 19.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING),
            format(text::UI_FONT, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING),
            format(text::UI_FONT, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING),
            format(text::ICON_FONT, 16.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER),
            format(text::ICON_FONT, 18.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER),
        ) else {
            return;
        };
        let fill = |r: D2D_RECT_F, radius: f32, color| {
            if let Ok(brush) = cx.gfx.brush(color) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(r, radius), &brush) };
            }
        };

        // Search field.
        let pad = PADDING * s;
        let field_rect = rect(pad, pad, cx.width - pad, pad + FIELD * s);
        let glyph_rect = rect(field_rect.left, field_rect.top, field_rect.left + 44.0 * s, field_rect.bottom);
        text::draw(cx, glyphs::SEARCH, &search_icon, glyph_rect, theme.text_dim);
        let text_rect = rect(glyph_rect.right, field_rect.top, field_rect.right - 12.0 * s, field_rect.bottom);
        if self.query.is_empty() {
            text::draw(cx, "Search apps, files, windows, or calculate", &field, text_rect, theme.text_dim);
        } else {
            if self.select_all {
                let (typed, _) = text::measure(&cx.gfx.dwrite, &self.query, &field, f32::MAX);
                let mut tint = theme.accent;
                tint.a = if theme.dark { 0.45 } else { 0.30 };
                let width = typed.min(text_rect.right - text_rect.left);
                fill(rect(text_rect.left - 1.0 * s, field_rect.top + 13.0 * s, text_rect.left + width + 1.0 * s, field_rect.bottom - 13.0 * s), 3.0 * s, tint);
            }
            text::draw(cx, &self.query, &field, text_rect, theme.text);
        }
        if self.caret && !self.select_all {
            let (typed, _) = text::measure(&cx.gfx.dwrite, &self.query, &field, f32::MAX);
            let x = (text_rect.left + typed + 1.0 * s).round();
            let caret = rect(x, field_rect.top + 15.0 * s, x + s.max(1.0), field_rect.bottom - 15.0 * s);
            fill(caret, 0.0, theme.accent);
        }
        if !self.results.is_empty()
            && let Ok(brush) = cx.gfx.brush(theme.border) {
                let y = field_rect.bottom + 2.0 * s;
                unsafe { cx.dc.FillRectangle(&rect(pad, y, cx.width - pad, y + s.max(1.0)), &brush) };
            }

        // Results.
        let icon_px = (ICON * s).round() as u32;
        for (index, candidate) in self.results.iter().enumerate() {
            let row = self.row_rect(index);
            let selected = index == self.selected;
            // A tinted row with a short accent bar reads as selected without a
            // full-strength block of colour in the middle of the screen.
            if selected {
                let mut tint = theme.accent;
                tint.a = if theme.dark { 0.30 } else { 0.18 };
                fill(row, 8.0 * s, tint);
                let bar_top = row.top + 10.0 * s;
                fill(rect(row.left + 2.0 * s, bar_top, row.left + 5.0 * s, row.bottom - 10.0 * s), 1.5 * s, theme.accent);
            } else if self.hot == Some(index) {
                fill(row, 8.0 * s, theme.hover);
            }
            let (fg, dim) = (theme.text, theme.text_dim);

            let mid = (row.top + row.bottom) / 2.0;
            // Whole pixels, exactly the bitmap's size: drawn 1:1, no resampling.
            let (left, top, size) = ((row.left + 10.0 * s).round(), (mid - icon_px as f32 / 2.0).round(), icon_px as f32);
            let icon_rect = rect(left, top, left + size, top + size);
            match &candidate.target {
                Target::App(target) => {
                    if !self.bitmaps.contains_key(target)
                        && let Some(image) = apps_index::icon(target, icon_px)
                            && let Ok(bitmap) = unsafe { cx.dc.CreateBitmapFromWicBitmap(&image, None) } {
                                self.bitmaps.insert(target.clone(), bitmap);
                            }
                    if let Some(bitmap) = self.bitmaps.get(target) {
                        unsafe {
                            cx.dc.DrawBitmap(bitmap, Some(&icon_rect), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        }
                    }
                }
                Target::Setting(_) => text::draw(cx, glyphs::SETTINGS, &icon, icon_rect, fg),
                Target::Session(action) => text::draw(cx, session_glyph(*action), &icon, icon_rect, fg),
                Target::Tool(tool) => text::draw(cx, match tool { Tool::Bookmarks => "\u{E8A4}", Tool::Clipboard => "\u{E77F}" }, &icon, icon_rect, fg),
                Target::Window(hwnd) => {
                    let model = self.model.as_ref().map(|m| m.borrow());
                    let source = model.as_ref().and_then(|m| m.window_icon(HWND(*hwnd as *mut _)));
                    let bitmap = source.and_then(|(key, image)| {
                        if !self.bitmaps.contains_key(&key)
                            && let Ok(bitmap) = unsafe { cx.dc.CreateBitmapFromWicBitmap(image, None) } {
                                self.bitmaps.insert(key.clone(), bitmap);
                            }
                        self.bitmaps.get(&key).cloned()
                    });
                    match bitmap {
                        Some(bitmap) => unsafe {
                            cx.dc.DrawBitmap(&bitmap, Some(&icon_rect), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        },
                        None => text::draw(cx, "\u{E737}", &icon, icon_rect, fg),
                    }
                }
                Target::Calc(_) => text::draw(cx, "\u{E8EF}", &icon, icon_rect, fg),
                Target::Open(target) => {
                    let glyph = if target.contains(':') && !target.contains(":\\") { "\u{E774}" } else { "\u{E8B7}" };
                    text::draw(cx, glyph, &icon, icon_rect, fg);
                }
                Target::Run(..) => text::draw(cx, "\u{E756}", &icon, icon_rect, fg),
                Target::Web(_) => text::draw(cx, glyphs::SEARCH, &icon, icon_rect, fg),
                Target::Timer(_) => text::draw(cx, glyphs::TIMER, &icon, icon_rect, fg),
                Target::File(_, folder) => text::draw(cx, if *folder { "\u{E8B7}" } else { "\u{E8A5}" }, &icon, icon_rect, fg),
            }

            let text_left = icon_rect.right + 12.0 * s;
            let text_right = row.right - 12.0 * s;
            text::draw(cx, &candidate.name, &name, rect(text_left, row.top + 4.0 * s, text_right, mid + 1.0 * s), fg);
            text::draw(cx, &self.subtitle(candidate), &detail, rect(text_left, mid, text_right, row.bottom - 5.0 * s), dim);
        }
        let target = self.hwnd.0 as usize;
        apps_index::fill_missing(move || bar::post_command(HWND(target as *mut _), CMD_ICONS));
    }

    fn char_input(&mut self, c: char) -> bool {
        match c {
            '\u{1b}' => {
                bar::close(self.hwnd);
                return false;
            }
            '\r' => {
                self.activate(self.selected);
                return true;
            }
            // Ctrl+A
            '\u{1}' => {
                self.select_all = !self.query.is_empty();
                return true;
            }
            // Ctrl+C copies the query when it is selected.
            '\u{3}' => {
                if self.select_all
                    && let Err(err) = clipboard::write_text(self.hwnd, &self.query) {
                        log::warn!("could not copy the query: {err}");
                    }
                return false;
            }
            // Ctrl+V
            '\u{16}' => {
                self.paste_clipboard();
                return false;
            }
            '\u{8}' | '\u{7f}' if std::mem::take(&mut self.select_all) => self.query.clear(),
            '\u{8}' => {
                self.query.pop();
            }
            // Ctrl+Backspace: delete the last word.
            '\u{7f}' => {
                let trimmed = self.query.trim_end().len();
                let cut = self.query[..trimmed].rfind(' ').map_or(0, |i| i + 1);
                self.query.truncate(cut);
            }
            '\t' => {
                if !self.results.is_empty() {
                    self.selected = (self.selected + 1) % self.results.len();
                }
                return true;
            }
            c if c.is_control() => return false,
            c => {
                if std::mem::take(&mut self.select_all) {
                    self.query.clear();
                }
                self.query.push(c);
            }
        }
        self.update_results();
        self.restart_caret();
        true
    }

    fn key_down(&mut self, vk: u16) -> bool {
        let count = self.results.len();
        if count == 0 {
            return false;
        }
        self.selected = match vk {
            v if v == VK_DOWN.0 => (self.selected + 1) % count,
            v if v == VK_UP.0 => (self.selected + count - 1) % count,
            v if v == VK_NEXT.0 => count - 1,
            v if v == VK_PRIOR.0 => 0,
            _ => return false,
        };
        self.armed = None;
        true
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let hot = self.row_at(x, y);
        std::mem::replace(&mut self.hot, hot) != hot
    }

    fn mouse_leave(&mut self) -> bool {
        self.hot.take().is_some()
    }

    fn mouse_up(&mut self, x: f32, y: f32, button: Button) -> bool {
        if button != Button::Left {
            return false;
        }
        match self.row_at(x, y) {
            Some(index) => {
                self.activate(index);
                true
            }
            None => false,
        }
    }

    fn wheel(&mut self, _x: f32, _y: f32, delta: i16) -> bool {
        let vk = if delta > 0 { VK_UP.0 } else { VK_DOWN.0 };
        self.key_down(vk)
    }

    fn timer(&mut self, id: usize) -> bool {
        if id != TIMER_CARET {
            return false;
        }
        self.caret = !self.caret;
        true
    }

    fn deactivated(&mut self) -> bool {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CARET);
        }
        true
    }
}
