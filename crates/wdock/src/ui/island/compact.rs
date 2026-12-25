//! The small pill: its resting content, the equalizer and the notices.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;

use super::layout::{Content, WIDTH_DOT};
use super::notice::{BATTERY_LOW, Notice, NoticeVisual};
use super::state::now_ms;
use super::style::{CONTROL, DIM, Formats, TEXT, phase_color, with_alpha};
use super::{GLYPH_MUSIC, GLYPH_TIMER, Island, LOG_TARGET};
use crate::model::pomodoro;
use crate::ui::bar::PaintCx;
use crate::ui::eq_layer::EqLayer;
use crate::ui::gfx::{rect, rgba, rounded};
use crate::ui::text;

const MIC_COLOR: D2D1_COLOR_F = rgba(255, 159, 10, 1.0);
const CAMERA_COLOR: D2D1_COLOR_F = rgba(48, 209, 88, 1.0);

/// Equalizer bar heights (0.2 ..= 1.0) for animation step `step`.
fn equalizer(step: u32) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (i, h) in out.iter_mut().enumerate() {
        // A cheap deterministic scramble: no two bars move alike.
        let v = (step.wrapping_mul(2654435761).wrapping_add(i as u32 * 40503) >> 16) & 0xFF;
        *h = 0.2 + 0.8 * v as f32 / 255.0;
    }
    out
}

impl Island {
    /// Puts the composition equalizer where this paint asked for it, building
    /// it on first use, or takes it off the window.
    pub(super) fn sync_eq_layer(&mut self, cx: &PaintCx) {
        let s = cx.scale;
        match (self.eq_at, &mut self.eq_layer) {
            (Some((x, mid)), Some(Ok(layer))) => layer.place(cx.gfx, x, mid, 12.0 * s),
            (Some((x, mid)), slot @ None) => {
                match EqLayer::new(cx.gfx, cx.root, 2.5 * s, 2.0 * s, 12.0 * s, rgba(255, 255, 255, 0.9)) {
                    Ok(mut layer) => {
                        layer.place(cx.gfx, x, mid, 12.0 * s);
                        *slot = Some(Ok(layer));
                    }
                    Err(err) => {
                        log::warn!(target: LOG_TARGET, "animated equalizer unavailable, repainting instead: {err}");
                        *slot = Some(Err(()));
                        self.schedule();
                    }
                }
            }
            (None, Some(Ok(layer))) => layer.detach(cx.gfx),
            _ => {}
        }
    }

    pub(super) fn paint_compact(&mut self, cx: &PaintCx, formats: &Formats, alpha: f32) {
        let s = cx.scale;
        let (w, h) = (cx.width, cx.height);
        let pad = 9.0 * s;
        let mid = h / 2.0;
        let content = self.content();
        let mut left = pad;
        let mut right = w - pad;
        // Privacy dots sit at the far left; everything else moves over.
        let dot = 3.5 * s;
        for (on, color) in [(self.privacy.mic, MIC_COLOR), (self.privacy.camera, CAMERA_COLOR)] {
            if !on {
                continue;
            }
            if let Ok(brush) = cx.gfx.brush(with_alpha(color, alpha)) {
                let ellipse = D2D1_ELLIPSE { point: windows_numerics::Vector2 { X: left + dot, Y: mid }, radiusX: dot, radiusY: dot };
                unsafe { cx.dc.FillEllipse(&ellipse, &brush) };
            }
            left += WIDTH_DOT * s;
        }

        if let Content::Media { .. } = content {
            let side = 18.0 * s;
            let dest = rect(left, mid - side / 2.0, left + side, mid + side / 2.0);
            if let Some(bitmap) = self.app_icon_bitmap(cx) {
                unsafe { cx.dc.DrawBitmap(&bitmap, Some(&dest), alpha, windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
            } else {
                text::draw(cx, GLYPH_MUSIC, &formats.icon_small, dest, with_alpha(DIM, alpha));
            }
            left += side + 8.0 * s;
        }
        if matches!(content, Content::Media { .. }) {
            // Equalizer: four bars, still when paused.
            let playing = self.media.as_ref().is_some_and(|m| m.playing);
            let (bar_w, gap, max_h) = (2.5 * s, 2.0 * s, 12.0 * s);
            let total = 4.0 * bar_w + 3.0 * gap;
            let x0 = if matches!(content, Content::Media { timer: true }) { left + 4.0 * s } else { right - total };
            // Fully compact and playing: the composition layer draws the moving
            // bars (it cannot fade, so it waits until the island has settled).
            let layered = playing && self.animate_eq && alpha >= 1.0 && !matches!(self.eq_layer, Some(Err(())));
            if layered {
                self.eq_at = Some((x0, mid));
            }
            let heights = match (playing, self.animate_eq) {
                _ if layered => [0.0; 4],
                // Only the timer fallback animates by repainting.
                (true, true) if matches!(self.eq_layer, Some(Err(()))) => equalizer(self.eq_step),
                // Still but clearly "playing": staggered bars, bright.
                (true, _) => [0.55, 0.95, 0.4, 0.75],
                (false, _) => [0.25; 4],
            };
            let color = if playing { rgba(255, 255, 255, 0.9 * alpha) } else { rgba(255, 255, 255, 0.4 * alpha) };
            if let Ok(brush) = cx.gfx.brush(color) {
                for (i, height) in heights.iter().enumerate().filter(|(_, h)| **h > 0.0) {
                    let x = x0 + i as f32 * (bar_w + gap);
                    let bh = max_h * height;
                    unsafe { cx.dc.FillRoundedRectangle(&rounded(rect(x, mid - bh / 2.0, x + bar_w, mid + bh / 2.0), bar_w / 2.0), &brush) };
                }
            }
        }
        if self.pomodoro.is_active() {
            let color = with_alpha(phase_color(self.pomodoro.phase()), alpha);
            let label = pomodoro::minutes(self.pomodoro.remaining_ms(now_ms()));
            let field = rect(w - pad - 40.0 * s, 0.0, right, h);
            text::draw(cx, &label, &formats.compact, field, color);
            if matches!(content, Content::Timer) {
                let glyph = rect(left, 0.0, left + 20.0 * s, h);
                text::draw(cx, GLYPH_TIMER, &formats.icon_small, glyph, color);
            }
            right = field.left;
        }
        let _ = right;
    }

    pub(super) fn paint_notice(&mut self, cx: &PaintCx, formats: &Formats, notice: &Notice, alpha: f32) {
        let s = cx.scale;
        let (w, h) = (cx.width, cx.height);
        if !matches!(notice.visual, NoticeVisual::Standard) {
            let badge = rect(14.0 * s, (h - 32.0 * s) / 2.0, 46.0 * s, (h + 32.0 * s) / 2.0);
            let (accent, title, detail) = match &notice.visual {
                NoticeVisual::Power(battery) => {
                    let (accent, title) = if battery.plugged {
                        (rgba(48, 209, 88, 1.0), "Charging")
                    } else if battery.percent <= BATTERY_LOW {
                        (rgba(255, 69, 58, 1.0), "On battery")
                    } else {
                        (rgba(255, 255, 255, 0.8), "On battery")
                    };
                    (accent, title, None)
                }
                NoticeVisual::Network { connected, detail } => (
                    if *connected { rgba(64, 156, 255, 1.0) } else { rgba(255, 159, 10, 1.0) },
                    if *connected { "Network connected" } else { "Network disconnected" },
                    Some(detail.as_str()),
                ),
                NoticeVisual::Standard => unreachable!(),
            };
            if let Ok(brush) = cx.gfx.brush(with_alpha(accent, alpha * 0.18)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(badge, 10.0 * s), &brush) };
            }
            if let NoticeVisual::Power(battery) = &notice.visual {
                // Draw a battery body and charge level, then overlay the bolt.
                let body = rect(badge.left + 5.0*s, badge.top + 10.0*s, badge.right - 7.0*s, badge.bottom - 10.0*s);
                if let Ok(brush) = cx.gfx.brush(with_alpha(accent, alpha)) {
                    unsafe {
                        cx.dc.DrawRoundedRectangle(&rounded(body, 2.5*s), &brush, 1.3*s, None);
                        cx.dc.FillRoundedRectangle(&rounded(rect(body.right + s, body.top + 4.0*s, body.right + 3.0*s, body.bottom - 4.0*s), s), &brush);
                        let inner = rect(body.left + 2.0*s, body.top + 2.0*s, body.left + 2.0*s + (body.right - body.left - 4.0*s) * f32::from(battery.percent.min(100)) / 100.0, body.bottom - 2.0*s);
                        if inner.right > inner.left { cx.dc.FillRoundedRectangle(&rounded(inner, s), &brush); }
                    }
                }
                if battery.plugged {
                    for (x, y) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                        text::draw(cx, crate::ui::glyphs::CHARGING, &formats.icon_small,
                            rect(badge.left + x*s, badge.top + y*s, badge.right + x*s, badge.bottom + y*s),
                            with_alpha(rgba(0, 0, 0, 1.0), alpha));
                    }
                    text::draw(cx, crate::ui::glyphs::CHARGING, &formats.icon_small, badge, with_alpha(TEXT, alpha));
                }
                text::draw(cx, &format!("{}%", battery.percent), &formats.compact,
                    rect(w - 58.0*s, 0.0, w - 16.0*s, h), with_alpha(accent, alpha));
            } else {
                text::draw(cx, notice.glyph, &formats.icon, badge, with_alpha(accent, alpha));
            }
            let right = if matches!(notice.visual, NoticeVisual::Power(_)) { w - 62.0*s } else { w - 16.0*s };
            let left = badge.right + 10.0*s;
            if right > left {
                if let Some(detail) = detail {
                    text::draw(cx, title, &formats.tab, rect(left, h/2.0 - 17.0*s, right, h/2.0), with_alpha(TEXT, alpha));
                    text::draw(cx, detail, &formats.small, rect(left, h/2.0, right, h/2.0 + 16.0*s), with_alpha(DIM, alpha));
                } else {
                    text::draw(cx, title, &formats.artist, rect(left, 0.0, right, h), with_alpha(TEXT, alpha));
                }
            }
            return;
        }
        let pad = 16.0 * s;
        let glyph = rect(pad, 0.0, pad + 22.0 * s, h);
        text::draw(cx, notice.glyph, &formats.icon, glyph, with_alpha(TEXT, alpha));
        let mut text_right = w - pad;
        if let Some(level) = notice.level {
            let bar_w = 84.0 * s;
            let track = rect(w - pad - bar_w, h / 2.0 - 2.0 * s, w - pad, h / 2.0 + 2.0 * s);
            if let Ok(brush) = cx.gfx.brush(with_alpha(CONTROL, alpha)) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(track, 2.0 * s), &brush) };
            }
            if let Ok(brush) = cx.gfx.brush(with_alpha(TEXT, alpha)) {
                let fill = rect(track.left, track.top, track.left + bar_w * level.clamp(0.0, 1.0), track.bottom);
                unsafe { cx.dc.FillRoundedRectangle(&rounded(fill, 2.0 * s), &brush) };
            }
            text_right = track.left - 10.0 * s;
        }
        text::draw(cx, &notice.text, &formats.artist, rect(glyph.right + 8.0 * s, 0.0, text_right, h), with_alpha(TEXT, alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equalizer_stays_in_range_and_moves() {
        for step in 0..50 {
            assert!(equalizer(step).iter().all(|h| (0.2..=1.0).contains(h)));
        }
        assert_ne!(equalizer(1), equalizer(2));
    }
}
