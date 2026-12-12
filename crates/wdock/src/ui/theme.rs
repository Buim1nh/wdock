use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

use crate::model::config::{Appearance, Backdrop, ThemeMode};
use crate::ui::gfx::rgba;

pub struct Theme {
    pub dark: bool,
    pub backdrop: Backdrop,
    pub text: D2D1_COLOR_F,
    /// Secondary labels.
    pub text_dim: D2D1_COLOR_F,
    /// Selection, slider fill, today in the calendar.
    pub accent: D2D1_COLOR_F,
    /// Text drawn on top of the accent colour.
    pub on_accent: D2D1_COLOR_F,
    /// Buttons and tiles at rest.
    pub control: D2D1_COLOR_F,
    /// Acrylic tint passed to DWM, 0xAABBGGRR.
    pub acrylic_tint: u32,
    /// Background fill when the backdrop is solid.
    pub solid_fill: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
}

impl Theme {
    pub fn resolve(appearance: &Appearance) -> Self {
        let dark = match appearance.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::Auto => !system_uses_light_theme(),
        };
        let accent = accent_color(&appearance.accent, dark);
        let on_accent = if luminance(accent) > 0.6 { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
        let mut theme = Self::base(dark, appearance.backdrop, accent, on_accent);
        if let Some(percent) = appearance.opacity() {
            theme.acrylic_tint = with_alpha(theme.acrylic_tint, percent);
            theme.solid_fill.a = (percent / 100.0).max(0.2);
        }
        theme
    }

    fn base(dark: bool, backdrop: Backdrop, accent: D2D1_COLOR_F, on_accent: D2D1_COLOR_F) -> Self {
        if dark {
            Self {
                dark,
                backdrop,
                text: rgba(255, 255, 255, 0.92),
                text_dim: rgba(255, 255, 255, 0.62),
                accent,
                on_accent,
                control: rgba(255, 255, 255, 0.08),
                acrylic_tint: 0x991E_1C1C,
                solid_fill: rgba(30, 30, 32, 0.94),
                border: rgba(255, 255, 255, 0.10),
                hover: rgba(255, 255, 255, 0.14),
            }
        } else {
            Self {
                dark,
                backdrop,
                text: rgba(0, 0, 0, 0.88),
                text_dim: rgba(0, 0, 0, 0.56),
                accent,
                on_accent,
                control: rgba(0, 0, 0, 0.06),
                acrylic_tint: 0x88F3_F3F3,
                solid_fill: rgba(246, 246, 248, 0.95),
                border: rgba(0, 0, 0, 0.10),
                hover: rgba(0, 0, 0, 0.08),
            }
        }
    }
}

/// Replaces the alpha byte of a 0xAABBGGRR tint.
fn with_alpha(tint: u32, percent: f32) -> u32 {
    let alpha = (percent.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u32;
    (alpha << 24) | (tint & 0x00FF_FFFF)
}

const CLASSIC_DARK: D2D1_COLOR_F = D2D1_COLOR_F { r: 10.0 / 255.0, g: 132.0 / 255.0, b: 1.0, a: 1.0 };
const CLASSIC_LIGHT: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.0, g: 122.0 / 255.0, b: 1.0, a: 1.0 };

fn accent_color(setting: &str, dark: bool) -> D2D1_COLOR_F {
    let classic = if dark { CLASSIC_DARK } else { CLASSIC_LIGHT };
    match setting.trim() {
        "blue" => classic,
        "system" => system_accent(dark).unwrap_or(classic),
        hex => parse_hex(hex).unwrap_or_else(|| {
            log::warn!("appearance.accent \"{hex}\" is not \"system\", \"blue\" or #RRGGBB");
            classic
        }),
    }
}

fn parse_hex(text: &str) -> Option<D2D1_COLOR_F> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(rgba((value >> 16) as u8, (value >> 8) as u8, value as u8, 1.0))
}

/// Windows' accent palette: eight RGBA entries from Light3 to Dark3. Like
/// Windows 11's own controls, dark mode uses Light2 and light mode Dark1, so
/// selection and slider fills keep enough contrast with the background.
fn system_accent(dark: bool) -> Option<D2D1_COLOR_F> {
    let mut palette = [0u8; 32];
    let mut size = palette.len() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent"),
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(palette.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() || size < 32 {
        return None;
    }
    let i = if dark { 1 } else { 4 } * 4;
    Some(rgba(palette[i], palette[i + 1], palette[i + 2], 1.0))
}

fn luminance(c: D2D1_COLOR_F) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

fn system_uses_light_theme() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && value != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::config::Appearance;

    #[test]
    fn opacity_sets_tint_and_solid_alpha() {
        assert_eq!(with_alpha(0x991E_1C1C, 100.0), 0xFF1E_1C1C);
        assert_eq!(with_alpha(0x991E_1C1C, 20.0), 0x331E_1C1C);
        let appearance = Appearance { theme: ThemeMode::Dark, opacity: Some(80.0), ..Appearance::default() };
        let theme = Theme::resolve(&appearance);
        assert_eq!(theme.acrylic_tint >> 24, 204);
        assert!((theme.solid_fill.a - 0.8).abs() < 1e-6);
        let default = Theme::resolve(&Appearance { theme: ThemeMode::Dark, ..Appearance::default() });
        assert_eq!(default.acrylic_tint, 0x991E_1C1C);
    }
}
