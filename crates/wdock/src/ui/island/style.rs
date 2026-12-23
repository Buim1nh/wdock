//! Colours and text formats shared by everything the island draws.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    IDWriteTextFormat,
};

use crate::model::pomodoro::Phase;
use crate::ui::bar::PaintCx;
use crate::ui::gfx::rgba;
use crate::ui::text;

const WORK_COLOR: D2D1_COLOR_F = rgba(255, 159, 10, 1.0);
const BREAK_COLOR: D2D1_COLOR_F = rgba(48, 209, 88, 1.0);
pub(super) const TEXT: D2D1_COLOR_F = rgba(255, 255, 255, 0.95);
pub(super) const DIM: D2D1_COLOR_F = rgba(255, 255, 255, 0.55);
pub(super) const CONTROL: D2D1_COLOR_F = rgba(255, 255, 255, 0.14);
pub(super) const SURFACE: D2D1_COLOR_F = rgba(255, 255, 255, 0.07);
pub(super) const TAB_SELECTED: D2D1_COLOR_F = rgba(255, 255, 255, 0.16);

pub(super) struct Formats {
    pub(super) icon: IDWriteTextFormat,
    pub(super) icon_small: IDWriteTextFormat,
    pub(super) title: IDWriteTextFormat,
    pub(super) artist: IDWriteTextFormat,
    pub(super) tab: IDWriteTextFormat,
    pub(super) small: IDWriteTextFormat,
    pub(super) small_center: IDWriteTextFormat,
    pub(super) small_right: IDWriteTextFormat,
    pub(super) time: IDWriteTextFormat,
    pub(super) compact: IDWriteTextFormat,
    pub(super) lyric: IDWriteTextFormat,
    pub(super) lyric_active: IDWriteTextFormat,
}

pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(super) fn with_alpha(color: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { a: color.a * alpha, ..color }
}

pub(super) fn phase_color(phase: Phase) -> D2D1_COLOR_F {
    match phase {
        Phase::Work => WORK_COLOR,
        Phase::Break => BREAK_COLOR,
    }
}

pub(super) fn build_formats(cx: &PaintCx) -> Option<Formats> {
    let s = cx.scale;
    let make = |family, size: f32, weight, align, ellipsis: bool| {
        let format = text::format_px(&cx.gfx.dwrite, family, size * s, weight, align, false).ok()?;
        if ellipsis {
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            unsafe {
                let sign = cx.gfx.dwrite.CreateEllipsisTrimmingSign(&format).ok();
                let _ = format.SetTrimming(&trimming, sign.as_ref());
            }
        }
        Some(format)
    };
    Some(Formats {
        icon: make(text::ICON_FONT, 16.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
        icon_small: make(text::ICON_FONT, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
        title: make(text::UI_FONT, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
        artist: make(text::UI_FONT, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
        tab: make(text::UI_FONT, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
        small: make(text::UI_FONT, 11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
        small_center: make(text::UI_FONT, 11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
        small_right: make(text::UI_FONT, 11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
        time: make(text::UI_FONT, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
        compact: make(text::UI_FONT, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
        lyric: make(text::UI_FONT, 17.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
        lyric_active: text::format_px(&cx.gfx.dwrite, text::UI_FONT, 20.0*s, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true).ok()?,
    })
}
