//! The Lyrics tab: the scrolling lines, their motion, and the background made
//! from the cover.

use std::mem::ManuallyDrop;
use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES, D2D1_ELLIPSE, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Matrix3x2;

use super::state::now_ms;
use super::style::{DIM, Formats, SURFACE, TAB_SELECTED, TEXT, lerp, with_alpha};
use super::{Hot, Island};
use crate::services::media;
use crate::ui::bar::PaintCx;
use crate::ui::gfx::{rect, rounded};
use crate::ui::text;

const LYRICS_BG_WIDTH: u32 = 40;
const LYRICS_BG_HEIGHT: u32 = 20;

#[derive(Default)]
pub(super) struct LyricMotion {
    track: String,
    line: String,
    first: String,
    next: String,
    progress: Option<f32>,
    offset: f32,
    velocity: f32,
    frame: Option<Instant>,
}

impl LyricMotion {
    fn update(&mut self, track: &str, live: &crate::services::lyrics::LiveLyrics, playing: bool) -> Option<f32> {
        let now = Instant::now();
        let dt = self.frame.replace(now).map_or(0.0, |previous| now.duration_since(previous).as_secs_f32().min(0.1));
        let start = live.active.saturating_sub(2);
        let first = live.lines.get(start).map_or("", String::as_str);
        let next = live.lines.get(start + 1).map_or("", String::as_str);
        let line = live.lines.get(live.active).map_or("", String::as_str);
        if self.track != track {
            self.offset = 0.0;
            self.velocity = 0.0;
            self.progress = live.progress;
        } else {
            if first != self.first && first == self.next && !first.is_empty() {
                self.offset = 29.0;
                self.velocity = 0.0;
            }
            if self.line != line { self.progress = live.progress; }
            else if let (Some(current), Some(target)) = (self.progress, live.progress) {
                // Ease between bridge samples; seek backwards and large jumps immediately.
                self.progress = Some(if !playing || target < current - 0.5 || (target - current).abs() > 8.0 {
                    target
                } else { current + (target - current) * (1.0 - (-dt * 18.0).exp()) });
            } else { self.progress = live.progress; }
        }
        // Critically damped spring: smooth arrival without oscillation.
        let omega = 18.0;
        let decay = (-omega * dt).exp();
        let velocity = self.velocity + omega * self.offset;
        self.offset = (self.offset + velocity * dt) * decay;
        self.velocity = (self.velocity - omega * velocity * dt) * decay;
        self.track = track.to_owned(); self.line = line.to_owned();
        self.first = first.to_owned(); self.next = next.to_owned();
        self.progress
    }
}

/// A small blurred, darkened cover-derived background, built once per track.
fn lyrics_background_pixels(art: Option<&media::Art>, colors: &[[u8; 3]]) -> Vec<u8> {
    let w = LYRICS_BG_WIDTH as usize;
    let h = LYRICS_BG_HEIGHT as usize;
    let mut pixels = vec![0u8; w * h * 4];
    let art = art.filter(|art| art.width > 0 && art.height > 0
        && (art.width as usize).checked_mul(art.height as usize).and_then(|n| n.checked_mul(4)).is_some_and(|n| n <= art.pixels.len()));
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            if matches!(colors.len(), 12 | 96) {
                let (grid_w, grid_h) = if colors.len() == 96 { (12, 8) } else { (4, 3) };
                let fx = x as f32 * (grid_w - 1) as f32 / (w - 1) as f32;
                let fy = y as f32 * (grid_h - 1) as f32 / (h - 1) as f32;
                let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(grid_w - 1), (y0 + 1).min(grid_h - 1));
                for c in 0..3 {
                    let sample = |xx: usize, yy: usize| f32::from(colors[yy * grid_w + xx][2 - c]);
                    let upper = lerp(sample(x0, y0), sample(x1, y0), fx.fract());
                    let lower = lerp(sample(x0, y1), sample(x1, y1), fx.fract());
                    pixels[i + c] = lerp(upper, lower, fy.fract()) as u8;
                }
            } else if let Some(art) = art {
                let sx = x * art.width as usize / w;
                let sy = y * art.height as usize / h;
                let source = (sy * art.width as usize + sx) * 4;
                pixels[i..i + 3].copy_from_slice(&art.pixels[source..source + 3]);
            } else {
                pixels[i] = (64 + x * 22 / w) as u8;
                pixels[i + 1] = (33 + y * 18 / h) as u8;
                pixels[i + 2] = (53 + x * 16 / w) as u8;
            }
            pixels[i + 3] = 255;
        }
    }
    // Repeated box passes soften artwork without holding a rendering effect
    // or doing work on every animation frame.
    for _ in 0..if colors.len() == 96 { 1 } else { 8 } {
        let previous = pixels.clone();
        for y in 0..h {
            for x in 0..w {
                let mut total = [0u32; 3];
                let mut count = 0;
                for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let i = (yy * w + xx) * 4;
                        for c in 0..3 { total[c] += u32::from(previous[i + c]); }
                        count += 1;
                    }
                }
                let i = (y * w + x) * 4;
                for c in 0..3 { pixels[i + c] = (total[c] / count) as u8; }
            }
        }
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        // Boost saturation before dimming, retaining contrast for white text.
        let luminance = f32::from(pixel[0]) * 0.114 + f32::from(pixel[1]) * 0.587 + f32::from(pixel[2]) * 0.299;
        let intensity = if colors.len() == 96 { 0.80 } else { 0.62 };
        for channel in &mut pixel[..3] {
            let saturated = luminance + (f32::from(*channel) - luminance) * 1.45;
            *channel = (saturated * intensity + 9.0).clamp(0.0, 255.0) as u8;
        }
    }
    pixels
}

impl Island {
    pub(super) fn paint_lyrics(&mut self, cx: &PaintCx, formats: &Formats, alpha: f32) {
        let s = cx.scale;
        let background = rect(16.0*s, 40.0*s, 664.0*s, 228.0*s);
        if let Some(bitmap) = self.lyrics_background_bitmap(cx) {
            let props = D2D1_BRUSH_PROPERTIES {
                opacity: alpha,
                transform: Matrix3x2 { M11: (background.right-background.left)/LYRICS_BG_WIDTH as f32, M12: 0.0,
                    M21: 0.0, M22: (background.bottom-background.top)/LYRICS_BG_HEIGHT as f32,
                    M31: background.left, M32: background.top },
            };
            let blend = self.lyrics_background_changed.map_or(1.0, |at| (at.elapsed().as_secs_f32() / 0.25).clamp(0.0, 1.0));
            if blend < 1.0 && let Some(previous) = &self.lyrics_background_previous
                && let Ok(brush) = unsafe { cx.dc.CreateBitmapBrush(previous, None, Some(&props)) } {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(background, 16.0*s), &brush) };
            }
            let mut current_props = props;
            if self.lyrics_background_previous.is_some() { current_props.opacity *= blend; }
            if let Ok(brush) = unsafe { cx.dc.CreateBitmapBrush(&bitmap, None, Some(&current_props)) } {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(background, 16.0*s), &brush) };
            }
        }
        let area = |top: f32, bottom: f32| rect(34.0*s, top*s, 645.0*s, bottom*s);
        if let Some((title, artist)) = self.media.as_ref().map(|m| (m.title.clone(), m.artist.clone())) {
            self.paint_art(cx, formats, rect(34.0*s, 50.0*s, 72.0*s, 88.0*s), 8.0*s, alpha);
            text::draw(cx, &title, &formats.title, rect(84.0*s, 49.0*s, 598.0*s, 70.0*s), with_alpha(TEXT, alpha));
            text::draw(cx, &artist, &formats.lyric, rect(84.0*s, 70.0*s, 598.0*s, 90.0*s), with_alpha(DIM, alpha));
        }
        let pin = rect(612.0*s, 52.0*s, 646.0*s, 86.0*s);
        if let Ok(brush) = cx.gfx.brush(with_alpha(if self.lyrics_pinned || self.hot == Some(Hot::PinLyrics) { TAB_SELECTED } else { SURFACE }, alpha)) {
            unsafe { cx.dc.FillRoundedRectangle(&rounded(pin, 17.0*s), &brush) };
        }
        text::draw(cx, "\u{E718}", &formats.icon_small, pin, with_alpha(if self.lyrics_pinned { TEXT } else { DIM }, alpha));
        let Some(media) = &self.media else {
            text::draw(cx, "Play a song to see lyrics", &formats.artist, area(62.0, 95.0), with_alpha(DIM, alpha));
            return;
        };
        if let Some(live) = crate::services::lyrics::timed(media).or_else(|| crate::services::lyrics::live(media)) {
            let track = format!("{}\u{0}{}", media.title, media.artist);
            let progress = self.lyric_motion.update(&track, &live, media.playing);
            let start = live.active.saturating_sub(1);
            let previous_height = if start < live.active {
                text::measure(&cx.gfx.dwrite, &live.lines[start], &formats.lyric_active, 611.0*s).1 / s + 10.0
            } else { 0.0 };
            let mut top = 132.0 - previous_height + self.lyric_motion.offset;
            unsafe { cx.dc.PushAxisAlignedClip(&area(96.0, 220.0), windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED); }
            for (index, line) in live.lines.iter().enumerate().skip(start).take(5) {
                let selected = index == live.active;
                let height = (text::measure(&cx.gfx.dwrite, line, &formats.lyric_active, 611.0*s).1 / s).max(28.0);
                let bounds = area(top, top + height);
                top += height + 10.0;
                if selected && line.chars().all(|ch| ch == '•' || ch.is_whitespace()) {
                    let time = now_ms() as f32 / 350.0;
                    for i in 0..3 {
                        let strength = 0.35 + 0.65 * (0.5 + 0.5 * (time - i as f32 * 0.85).sin());
                        let dot = D2D1_ELLIPSE { point: windows_numerics::Vector2 { X: bounds.left + (6.0 + i as f32 * 14.0) * s, Y: (bounds.top + bounds.bottom) / 2.0 }, radiusX: 3.5*s, radiusY: 3.5*s };
                        if let Ok(brush) = cx.gfx.brush(with_alpha(TEXT, alpha * strength)) { unsafe { cx.dc.FillEllipse(&dot, &brush) }; }
                    }
                    continue;
                }
                if selected && let Some(progress) = progress {
                    text::draw_karaoke(cx, line, &formats.lyric_active, bounds, progress, alpha);
                } else {
                    let distance = index.abs_diff(live.active);
                    let opacity = if selected { 1.0 } else if distance == 1 { 0.48 } else { 0.25 };
                    text::draw(cx, line, &formats.lyric_active, bounds,
                        with_alpha(TEXT, alpha * opacity));
                }
            }
            unsafe { cx.dc.PopAxisAlignedClip(); }
            return;
        }
        text::draw(cx, "Waiting for Spicy Lyrics", &formats.artist, area(105.0, 135.0), with_alpha(DIM, alpha));
    }

    fn lyrics_background_bitmap(&mut self, cx: &PaintCx) -> Option<ID2D1Bitmap1> {
        let media = self.media.as_ref();
        let track = media.map_or_else(String::new, |m| format!("{}\u{0}{}\u{0}{}", m.title, m.artist, m.album));
        if self.lyrics_background_track != track {
            self.lyrics_background = None;
            self.lyrics_background_previous = None;
            self.lyrics_background_changed = None;
            self.lyrics_background_track = track;
            self.lyrics_warp_source.clear();
        }
        let palette = media.and_then(|m| crate::services::lyrics::timed(m).or_else(|| crate::services::lyrics::live(m))).map_or_else(Vec::new, |live| live.colors);
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        media.map_or(0, |m| m.art_id).hash(&mut hash);
        palette.hash(&mut hash);
        let id = hash.finish();
        if let Some((cached, bitmap)) = &self.lyrics_background && *cached == id {
            let now = Instant::now();
            let dt = self.lyrics_warp_frame.replace(now).map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
            if self.lyrics_background_motion && self.hovered && media.is_some_and(|m| m.playing) { self.lyrics_warp_time += dt * 0.35; }
            let pixels = if self.lyrics_background_motion {
                crate::ui::kawarp::warp(&self.lyrics_warp_source, LYRICS_BG_WIDTH as usize, LYRICS_BG_HEIGHT as usize, self.lyrics_warp_time)
            } else { self.lyrics_warp_source.clone() };
            if !pixels.is_empty() { let _ = unsafe { bitmap.CopyFromMemory(None, pixels.as_ptr().cast(), LYRICS_BG_WIDTH * 4) }; }
            return Some(bitmap.clone());
        }
        let art = media.filter(|m| !m.art_is_icon).and_then(|m| m.art.as_deref());
        let pixels = lyrics_background_pixels(art, &palette);
        self.lyrics_warp_source = pixels.clone();
        self.lyrics_warp_frame = Some(Instant::now());
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: ManuallyDrop::new(None),
        };
        let bitmap = unsafe { cx.dc.CreateBitmap(D2D_SIZE_U { width: LYRICS_BG_WIDTH, height: LYRICS_BG_HEIGHT },
            Some(pixels.as_ptr().cast()), LYRICS_BG_WIDTH * 4, &props) }.ok()?;
        self.lyrics_background_previous = self.lyrics_background.take().map(|(_, bitmap)| bitmap);
        self.lyrics_background_changed = Some(Instant::now());
        self.lyrics_background = Some((id, bitmap.clone()));
        Some(bitmap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_background_uses_art_and_handles_missing_or_invalid_pixels() {
        let fallback = lyrics_background_pixels(None, &[]);
        assert_eq!(fallback.len(), (LYRICS_BG_WIDTH * LYRICS_BG_HEIGHT * 4) as usize);
        let art = media::Art { width: 1, height: 1, pixels: vec![20, 40, 200, 255] };
        let background = lyrics_background_pixels(Some(&art), &[]);
        assert_ne!(background, fallback);
        assert!(background.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
        let invalid = media::Art { width: 2, height: 2, pixels: vec![] };
        assert_eq!(lyrics_background_pixels(Some(&invalid), &[]), fallback);
        assert_ne!(lyrics_background_pixels(Some(&art), &[[240, 20, 10]; 12]), background);
    }
}
