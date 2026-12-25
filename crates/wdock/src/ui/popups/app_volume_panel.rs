//! The apps playing sound, under the Sound slider of quick settings. It
//! listens to Core Audio only while it exists, that is while expanded.

use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, ID2D1Bitmap1};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::services::audio::sessions::{App, Icon, Sessions, Snapshot, State};
use crate::ui::{bar::PaintCx, gfx::{rect, rgba, rounded}, glyphs, text};

const ROW: f32 = 46.0;
const MESSAGE: f32 = 32.0;
/// More apps than this scroll inside the list.
const MAX_ROWS: usize = 5;
const ICON: f32 = 24.0;
const NAME: f32 = 20.0;
const MUTE: f32 = 30.0;
const KNOB: f32 = 6.0;
/// "AppIconDefault", until the app's own icon is known.
const DEFAULT_APP: &str = "\u{ECAA}";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AppVolumeHit { Mute(usize), Slider(usize) }

pub struct AppVolumePanel {
    /// `None` only in tests.
    sessions: Option<Sessions>,
    snapshot: Snapshot,
    scroll: usize,
    targets: Vec<(AppVolumeHit, D2D_RECT_F)>,
    bounds: D2D_RECT_F,
    /// By app key: rows move when apps come and go, a drag must not.
    drag: Option<(String, f32)>,
    pressed: Option<String>,
    bitmaps: HashMap<String, (std::sync::Arc<Icon>, ID2D1Bitmap1)>,
}

impl AppVolumePanel {
    pub fn open(notify: HWND, scale: f32) -> Self {
        let mut panel = Self::preview(Snapshot::default());
        panel.sessions = Some(Sessions::open(notify, (ICON * scale).ceil() as u32));
        panel
    }

    fn preview(snapshot: Snapshot) -> Self {
        Self {
            sessions: None,
            snapshot,
            scroll: 0,
            targets: Vec::new(),
            bounds: rect(0.0, 0.0, 0.0, 0.0),
            drag: None,
            pressed: None,
            bitmaps: HashMap::new(),
        }
    }

    /// False when Windows gives no sessions; the caller hides the section.
    pub fn available(&self) -> bool { self.snapshot.state != State::Unavailable }

    pub fn dragging(&self) -> bool { self.drag.is_some() }

    /// The default output changed.
    pub fn rebind(&self) {
        if let Some(sessions) = &self.sessions { sessions.rebind(); }
    }

    pub fn refresh(&mut self) -> bool {
        let Some(sessions) = &self.sessions else { return false; };
        self.show(sessions.snapshot())
    }

    fn show(&mut self, snapshot: Snapshot) -> bool {
        if snapshot == self.snapshot { return false; }
        self.bitmaps.retain(|key, _| snapshot.apps.iter().any(|a| a.key == *key));
        self.snapshot = snapshot;
        self.scroll = self.scroll.min(self.max_scroll());
        true
    }

    fn max_scroll(&self) -> usize { self.snapshot.apps.len().saturating_sub(MAX_ROWS) }

    fn message(&self) -> Option<&'static str> {
        match self.snapshot.state {
            State::Loading => Some("Loading…"),
            _ if self.snapshot.apps.is_empty() => Some("No apps are using sound"),
            _ => None,
        }
    }

    pub fn layout(&mut self, left: f32, right: f32, top: f32, s: f32) -> f32 {
        self.targets.clear();
        let mut y = top;
        if self.message().is_some() {
            y += MESSAGE * s;
        } else {
            for index in self.scroll..(self.scroll + MAX_ROWS).min(self.snapshot.apps.len()) {
                let mute = rect(right - MUTE * s, y + (ROW - MUTE) / 2.0 * s, right, y + (ROW + MUTE) / 2.0 * s);
                self.targets.push((AppVolumeHit::Mute(index), mute));
                self.targets.push((AppVolumeHit::Slider(index), rect(left + (ICON + 10.0) * s, y + NAME * s, mute.left - 8.0 * s, y + (ROW - 4.0) * s)));
                y += ROW * s;
            }
        }
        self.bounds = rect(left, top, right, y);
        y
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<AppVolumeHit> {
        self.targets.iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(hit, _)| *hit)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let r = self.bounds;
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }

    pub fn wheel(&mut self, delta: i16) -> bool {
        if self.dragging() { return false; }
        let next = if delta > 0 { self.scroll.saturating_sub(1) } else { (self.scroll + 1).min(self.max_scroll()) };
        std::mem::replace(&mut self.scroll, next) != next
    }

    /// Returns whether a slider drag started, which needs the mouse captured.
    pub fn press(&mut self, hit: AppVolumeHit, x: f32, s: f32) -> bool {
        match hit {
            AppVolumeHit::Mute(index) => {
                self.pressed = self.snapshot.apps.get(index).map(|a| a.key.clone());
                false
            }
            AppVolumeHit::Slider(index) => {
                let Some(app) = self.snapshot.apps.get(index) else { return false; };
                self.drag = Some((app.key.clone(), shown_level(app)));
                self.drag_to(x, s);
                true
            }
        }
    }

    pub fn drag_to(&mut self, x: f32, s: f32) {
        // Every row's slider spans the same width, so any one gives the scale.
        let Some(track) = self.targets.iter().find(|(h, _)| matches!(h, AppVolumeHit::Slider(_))).map(|(_, r)| *r) else { return; };
        let Some((key, value)) = &mut self.drag else { return; };
        let inset = KNOB * s;
        let next = ((x - track.left - inset) / (track.right - track.left - 2.0 * inset)).clamp(0.0, 1.0);
        if next == *value { return; }
        *value = next;
        if let Some(sessions) = &self.sessions { sessions.set_level(key, next); }
        // Show it at once; the worker answers with what Windows accepted.
        if let Some(app) = self.snapshot.apps.iter_mut().find(|a| a.key == *key) {
            app.level = next;
            if next > 0.0 { app.muted = false; }
        }
    }

    pub fn end_drag(&mut self) -> bool { self.drag.take().is_some() }

    /// The button went up over `hit`. Mutes only the app that was pressed.
    pub fn release(&mut self, hit: Option<AppVolumeHit>) -> bool {
        let pressed = self.pressed.take();
        let Some(AppVolumeHit::Mute(index)) = hit else { return false; };
        let Some(app) = self.snapshot.apps.get_mut(index).filter(|a| Some(&a.key) == pressed.as_ref()) else { return false; };
        app.muted = !app.muted;
        if let Some(sessions) = &self.sessions { sessions.set_muted(&app.key, app.muted); }
        true
    }

    fn value(&self, app: &App) -> f32 {
        self.drag.as_ref().filter(|(key, _)| *key == app.key).map_or_else(|| shown_level(app), |(_, value)| *value)
    }

    pub fn paint(&mut self, cx: &PaintCx, hot: Option<AppVolumeHit>) {
        let s = cx.scale;
        let theme = cx.theme;
        let make = |family, size: f32, align| text::format_px(&cx.gfx.dwrite, family, size * s, DWRITE_FONT_WEIGHT_NORMAL, align, false);
        let (Ok(name), Ok(percent), Ok(centred), Ok(glyph)) = (
            make(text::UI_FONT, 12.0, DWRITE_TEXT_ALIGNMENT_LEADING),
            make(text::UI_FONT, 11.0, DWRITE_TEXT_ALIGNMENT_TRAILING),
            make(text::UI_FONT, 12.0, DWRITE_TEXT_ALIGNMENT_CENTER),
            make(text::ICON_FONT, 13.0, DWRITE_TEXT_ALIGNMENT_CENTER),
        ) else { return; };
        unsafe {
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            let sign = cx.gfx.dwrite.CreateEllipsisTrimmingSign(&name).ok();
            let _ = name.SetTrimming(&trimming, sign.as_ref());
        }
        if let Some(message) = self.message() {
            text::draw(cx, message, &centred, self.bounds, theme.text_dim);
            return;
        }
        let fill = |r: D2D_RECT_F, radius, color| {
            if let Ok(brush) = cx.gfx.brush(color) { unsafe { cx.dc.FillRoundedRectangle(&rounded(r, radius), &brush); } }
        };
        for &(hit, r) in &self.targets {
            match hit {
                AppVolumeHit::Mute(index) => {
                    let Some(app) = self.snapshot.apps.get(index) else { continue; };
                    fill(r, MUTE / 2.0 * s, if hot == Some(hit) { theme.hover } else { theme.control });
                    text::draw(cx, glyphs::volume(self.value(app), app.muted), &glyph, r, if app.muted { theme.text_dim } else { theme.text });
                }
                AppVolumeHit::Slider(index) => {
                    let Some(app) = self.snapshot.apps.get(index) else { continue; };
                    let row_top = r.top - NAME * s;
                    let icon_top = row_top + (ROW - ICON) / 2.0 * s;
                    let icon = rect(self.bounds.left, icon_top, self.bounds.left + ICON * s, icon_top + ICON * s);
                    match bitmap(cx, &mut self.bitmaps, app) {
                        Some(image) => unsafe {
                            let opacity = if app.muted { 0.5 } else { 1.0 };
                            cx.dc.DrawBitmap(&image, Some(&icon), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        },
                        None => text::draw(cx, if app.system { glyphs::SPEAKER } else { DEFAULT_APP }, &glyph, icon, theme.text_dim),
                    }
                    let value = self.value(app);
                    let inset = KNOB * s;
                    let label = rect(r.left + inset, row_top + 3.0 * s, r.right - 40.0 * s, r.top + 1.0 * s);
                    text::draw(cx, &app.name, &name, label, if app.muted { theme.text_dim } else { theme.text });
                    let shown = if app.muted { "Muted".to_owned() } else { format!("{}%", (value * 100.0).round() as u32) };
                    text::draw(cx, &shown, &percent, rect(label.right, label.top, r.right, label.bottom), theme.text_dim);
                    let mid = (r.top + r.bottom) / 2.0;
                    let track = rect(r.left + inset, mid - 3.0 * s, r.right - inset, mid + 3.0 * s);
                    fill(track, 3.0 * s, theme.control);
                    let x = track.left + (track.right - track.left) * value;
                    if x > track.left { fill(rect(track.left, track.top, x, track.bottom), 3.0 * s, theme.accent); }
                    let knob = rect(x - inset, mid - inset, x + inset, mid + inset);
                    fill(knob, inset, rgba(255, 255, 255, 1.0));
                    if let Ok(brush) = cx.gfx.brush(rgba(0, 0, 0, if theme.dark { 0.35 } else { 0.18 })) {
                        unsafe { cx.dc.DrawRoundedRectangle(&rounded(knob, inset), &brush, s.max(1.0) * 0.75, None) };
                    }
                }
            }
        }
        let count = self.snapshot.apps.len();
        if count > MAX_ROWS {
            // In the panel's margin, clear of the panel's own scroll bar.
            let height = self.bounds.bottom - self.bounds.top;
            let thumb = height * MAX_ROWS as f32 / count as f32;
            let top = self.bounds.top + (height - thumb) * self.scroll as f32 / self.max_scroll() as f32;
            fill(rect(self.bounds.right + 2.0 * s, top, self.bounds.right + 5.0 * s, top + thumb), 1.5 * s, theme.text_dim);
        }
    }

    #[cfg(test)]
    pub(super) fn fixture(count: usize) -> Self {
        let apps = (0..count).map(|i| App {
            key: format!("app-{i}"),
            name: if i == 0 { "System sounds".into() } else { format!("App {i} with a very long name that has to be cut") },
            system: i == 0,
            level: 0.5,
            muted: false,
            icon: None,
        }).collect();
        Self::preview(Snapshot { state: State::Ready, apps })
    }

    #[cfg(test)]
    pub(super) fn set_state(&mut self, state: State) { self.snapshot.state = state; }
}

/// Like the main slider, a muted app sits at zero.
fn shown_level(app: &App) -> f32 { if app.muted { 0.0 } else { app.level } }

fn bitmap(cx: &PaintCx, cache: &mut HashMap<String, (std::sync::Arc<Icon>, ID2D1Bitmap1)>, app: &App) -> Option<ID2D1Bitmap1> {
    let icon = app.icon.as_ref()?;
    if let Some((source, bitmap)) = cache.get(&app.key)
        && std::sync::Arc::ptr_eq(source, icon) {
            return Some(bitmap.clone());
        }
    let properties = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    let size = D2D_SIZE_U { width: icon.width, height: icon.height };
    let bitmap = unsafe { cx.dc.CreateBitmap(size, Some(icon.pixels.as_ptr().cast()), icon.width * 4, &properties) }
        .inspect_err(|err| log::debug!("app volume icon: {err}")).ok()?;
    cache.insert(app.key.clone(), (icon.clone(), bitmap.clone()));
    Some(bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slider(panel: &AppVolumePanel, index: usize) -> D2D_RECT_F {
        panel.targets.iter().find(|(h, _)| *h == AppVolumeHit::Slider(index)).map(|(_, r)| *r).expect("slider")
    }

    #[test]
    fn messages_follow_the_state() {
        let mut panel = AppVolumePanel::fixture(0);
        assert_eq!(panel.message(), Some("No apps are using sound"));
        panel.set_state(State::Loading);
        assert_eq!(panel.message(), Some("Loading…"));
        assert!(panel.available());
        panel.set_state(State::Unavailable);
        assert!(!panel.available());
        assert_eq!(AppVolumePanel::fixture(1).message(), None);
    }

    #[test]
    fn rows_fit_and_do_not_overlap_at_fractional_dpi() {
        for s in [1.0, 1.25, 1.5] {
            let mut panel = AppVolumePanel::fixture(3);
            let bottom = panel.layout(14.0 * s, 286.0 * s, 100.0 * s, s);
            assert!((bottom - (100.0 + 3.0 * ROW) * s).abs() < 0.01);
            assert_eq!(panel.targets.len(), 6);
            for (i, (_, a)) in panel.targets.iter().enumerate() {
                assert!(a.left >= 14.0 * s && a.right <= 286.0 * s && a.top >= 100.0 * s && a.bottom <= bottom);
                assert!(a.right - a.left >= 24.0 * s && a.bottom - a.top >= 20.0 * s);
                for (_, b) in &panel.targets[i + 1..] {
                    assert!(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top);
                }
            }
        }
    }

    #[test]
    fn long_list_scrolls_and_stays_in_range_when_apps_quit() {
        let mut panel = AppVolumePanel::fixture(12);
        let full = panel.layout(14.0, 286.0, 0.0, 1.0);
        assert_eq!(full, ROW * MAX_ROWS as f32);
        for _ in 0..20 { panel.wheel(-120); }
        panel.layout(14.0, 286.0, 0.0, 1.0);
        assert_eq!(panel.hit(60.0, 30.0), Some(AppVolumeHit::Slider(7)));
        assert!(!panel.wheel(-120), "the end hands the wheel to the panel around it");
        assert!(panel.show(AppVolumePanel::fixture(6).snapshot));
        panel.layout(14.0, 286.0, 0.0, 1.0);
        assert_eq!(panel.hit(60.0, 30.0), Some(AppVolumeHit::Slider(1)));
        assert!(panel.show(AppVolumePanel::fixture(2).snapshot));
        assert_eq!(panel.scroll, 0);
    }

    #[test]
    fn a_drag_follows_its_app_when_rows_move() {
        let mut panel = AppVolumePanel::fixture(3);
        panel.layout(14.0, 286.0, 0.0, 1.0);
        let track = slider(&panel, 2);
        assert!(panel.press(AppVolumeHit::Slider(2), track.right, 1.0));
        assert_eq!(panel.snapshot.apps[2].level, 1.0);
        // The first app quits and Windows reports an older level.
        let mut next = AppVolumePanel::fixture(3).snapshot;
        next.apps.remove(1);
        panel.show(next);
        panel.layout(14.0, 286.0, 0.0, 1.0);
        assert_eq!(panel.value(&panel.snapshot.apps[1]), 1.0);
        panel.drag_to(track.left - 50.0, 1.0);
        assert_eq!((panel.snapshot.apps[0].level, panel.snapshot.apps[1].level), (0.5, 0.0));
        assert!(panel.end_drag() && !panel.dragging());
    }

    #[test]
    fn mute_needs_press_and_release_on_the_same_app() {
        let mut panel = AppVolumePanel::fixture(3);
        assert!(!panel.press(AppVolumeHit::Mute(1), 0.0, 1.0));
        assert!(panel.release(Some(AppVolumeHit::Mute(1))));
        assert!(panel.snapshot.apps[1].muted);
        assert_eq!(panel.value(&panel.snapshot.apps[1]), 0.0);
        panel.press(AppVolumeHit::Mute(1), 0.0, 1.0);
        panel.snapshot.apps.remove(1);
        assert!(!panel.release(Some(AppVolumeHit::Mute(1))), "another app moved under the cursor");
        assert!(!panel.release(None));
        assert!(!panel.snapshot.apps[1].muted);
    }

    #[test]
    fn moving_the_slider_of_a_muted_app_unmutes_it() {
        let mut panel = AppVolumePanel::fixture(2);
        panel.snapshot.apps[1].muted = true;
        panel.layout(14.0, 286.0, 0.0, 1.0);
        let track = slider(&panel, 1);
        panel.press(AppVolumeHit::Slider(1), (track.left + track.right) / 2.0, 1.0);
        assert!(!panel.snapshot.apps[1].muted);
        assert!((panel.snapshot.apps[1].level - 0.5).abs() < 0.01);
    }
}
