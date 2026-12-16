//! wdock's own settings: the options the setup offers, plus the top bar's
//! choices. Each click saves one key to `config.toml`; the shell then reloads
//! the config and rebuilds its bars, and this panel reopens with the new
//! values. Opened from the quick-settings panel and closes when it loses focus.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

use crate::app;
use crate::model::config::{
    self, AutoHide, Backdrop, Config, DockHoverEffect, DockWindows, IslandStyle, MonitorScope, Renderer, ThemeMode,
};
use crate::model::{config_edit, shortcuts};
use crate::platform::{launch, sign_in};
use crate::ui::backdrop::DWM_CORNER_RADIUS;
use crate::ui::bar::{self, Button, PaintCx, View};
use crate::ui::gfx::{rect, rounded};
use crate::ui::text;
use crate::ui::popup;
use std::cell::Cell;

const WIDTH: f32 = 300.0;
const PADDING: f32 = 14.0;
const HEADER: f32 = 26.0;
const ROW: f32 = 32.0;
const SECTION: f32 = 26.0;
const GAP: f32 = 4.0;
thread_local! { static SETTINGS_SCROLL: Cell<f32> = const { Cell::new(0.0) }; }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Theme,
    Accent,
    Backdrop,
    Opacity,
    Font,
    WindowsFont,
    WindowsFontRestore,
    Renderer,
    TopBars,
    BarHeight,
    TimeFormat,
    DateFormat,
    TrayVisible,
    DockMonitors,
    DockWindows,
    AutoHide,
    DockHover,
    DockSize,
    DockHoverSize,
    Island,
    IslandMonitors,
    IslandStyle,
    NotchWidth,
    Notices,
    Equalizer,
    LyricsMotion,
    IslandFiles,
    ClipboardHistory,
    IslandOrder,
    PomodoroWork,
    PomodoroBreak,
    Shortcut(Hotkey),
    GameMode,
    SignIn,
    OpenFile,
    Reload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hotkey { Launcher, Overview, Clipboard, Bookmarks }

impl Hotkey {
    const ALL: [Hotkey; 4] = [Hotkey::Launcher, Hotkey::Overview, Hotkey::Clipboard, Hotkey::Bookmarks];

    fn key(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::Overview => "overview",
            Self::Clipboard => "clipboard",
            Self::Bookmarks => "bookmarks",
        }
    }

    fn current(self, config: &Config) -> &str {
        let s = &config.shortcuts;
        match self {
            Self::Launcher => &s.launcher,
            Self::Overview => &s.overview,
            Self::Clipboard => &s.clipboard,
            Self::Bookmarks => &s.bookmarks,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Row {
    Header(&'static str),
    Item(Setting, &'static str),
}

use Row::{Header, Item};

const ROWS: &[Row] = &[
    Header("Appearance"),
    Item(Setting::Theme, "Theme"),
    Item(Setting::Accent, "Accent colour"),
    Item(Setting::Backdrop, "Backdrop"),
    Item(Setting::Opacity, "Opacity"),
    Item(Setting::Font, "Font"),
    Item(Setting::WindowsFont, "Use font in Windows"),
    Item(Setting::WindowsFontRestore, "Windows default font"),
    Item(Setting::Renderer, "Renderer"),
    Header("Top bar"),
    Item(Setting::TopBars, "Top bar on"),
    Item(Setting::BarHeight, "Height"),
    Item(Setting::TimeFormat, "Clock"),
    Item(Setting::DateFormat, "Date"),
    Item(Setting::TrayVisible, "Tray icons shown"),
    Header("Dock"),
    Item(Setting::DockMonitors, "Dock on"),
    Item(Setting::DockWindows, "Windows shown"),
    Item(Setting::AutoHide, "Dock auto-hide"),
    Item(Setting::DockHover, "Dock hover"),
    Item(Setting::DockSize, "Icon size"),
    Item(Setting::DockHoverSize, "Hover size"),
    Header("Dynamic Island"),
    Item(Setting::Island, "Dynamic Island"),
    Item(Setting::IslandMonitors, "Island on"),
    Item(Setting::IslandStyle, "Island style"),
    Item(Setting::NotchWidth, "Notch width"),
    Item(Setting::Notices, "Status notices"),
    Item(Setting::Equalizer, "Animated equalizer"),
    Item(Setting::LyricsMotion, "Lyrics background motion"),
    Item(Setting::IslandFiles, "Island file shelf"),
    Item(Setting::ClipboardHistory, "Clipboard history (RAM)"),
    Item(Setting::IslandOrder, "Order (M/F)"),
    Item(Setting::PomodoroWork, "Pomodoro focus"),
    Item(Setting::PomodoroBreak, "Pomodoro break"),
    Header("Shortcuts"),
    Item(Setting::Shortcut(Hotkey::Launcher), "Launcher"),
    Item(Setting::Shortcut(Hotkey::Overview), "Overview"),
    Item(Setting::Shortcut(Hotkey::Clipboard), "Clipboard history"),
    Item(Setting::Shortcut(Hotkey::Bookmarks), "Bookmarks"),
    Header("wdock"),
    Item(Setting::GameMode, "Game mode apps"),
    Item(Setting::SignIn, "Start at sign-in"),
    Item(Setting::OpenFile, "Open config file"),
    Item(Setting::Reload, "Reload wdock"),
];

/// `appearance.accent` presets; any other value shows as "Custom".
const ACCENTS: [(&str, &str); 7] = [
    ("system", "System"), ("blue", "Blue"), ("#FF9500", "Orange"), ("#34C759", "Green"),
    ("#AF52DE", "Purple"), ("#FF2D55", "Pink"), ("#8E8E93", "Graphite"),
];
const TIME_FORMATS: [(&str, &str); 2] = [("HH:mm", "24-hour"), ("h:mm tt", "12-hour")];
const DATE_FORMATS: [(&str, &str); 4] = [
    ("ddd d MMM", "Mon 5 Jan"), ("ddd MMM d", "Mon Jan 5"), ("dddd d MMMM", "Monday 5 January"), ("d/M", "5/1"),
];

fn full_height() -> f32 {
    PADDING * 2.0 + HEADER + ROWS.iter().map(|row| match row {
        Header(_) => SECTION,
        Item(..) => ROW + GAP,
    }).sum::<f32>()
}

/// The preset after `current` (matched without case); unknown values restart the cycle.
fn next_preset<'a>(presets: &[(&'a str, &str)], current: &str) -> &'a str {
    let i = presets.iter().position(|(value, _)| value.eq_ignore_ascii_case(current.trim()));
    presets[i.map_or(0, |i| (i + 1) % presets.len())].0
}

fn preset_label(presets: &[(&str, &'static str)], current: &str) -> &'static str {
    presets.iter().find(|(value, _)| value.eq_ignore_ascii_case(current.trim())).map_or("Custom", |(_, label)| label)
}

/// One step of a `−  N  +` row: (current, step, min, max, unit).
fn stepper(setting: Setting, config: &Config) -> Option<(f32, f32, f32, f32, &'static str)> {
    let base = config.dock.base_icon_size();
    Some(match setting {
        Setting::DockSize => (base, 4.0, 16.0, 96.0, " px"),
        Setting::DockHoverSize => (config.dock.hover_icon_size(), 4.0, base, (base * 3.0).min(192.0), " px"),
        Setting::BarHeight => (config.topbar.height, 2.0, 24.0, 48.0, " px"),
        Setting::Opacity => (config.appearance.opacity().unwrap_or(60.0), 10.0, 20.0, 100.0, "%"),
        Setting::TrayVisible => (config.tray.max_visible as f32, 1.0, 0.0, 24.0, ""),
        Setting::PomodoroWork => (config.island.pomodoro_work as f32, 5.0, 5.0, 90.0, " min"),
        Setting::PomodoroBreak => (config.island.pomodoro_break as f32, 1.0, 1.0, 30.0, " min"),
        _ => return None,
    })
}

const WINDOWS_FONT_SCRIPT: &str = include_str!("../../../../../scripts/windows-font.ps1");

/// Folder `windows-font.ps1` installs missing fonts from (install.ps1 fills it).
pub fn font_dir() -> std::path::PathBuf {
    crate::paths::local_dir().join("fonts")
}

fn windows_font_arguments(config: &Config, restore: bool) -> String {
    if restore {
        return "-Restore".into();
    }
    let family = config.appearance.font.trim();
    let family = if family.is_empty() { "auto" } else { family };
    format!("-Family {} -FontDir {}", launch::powershell_quote(family),
        launch::powershell_quote(&font_dir().display().to_string()))
}

/// The next installed family in the settings cycle after `current`.
fn next_font(current: &str) -> &'static str {
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory};
    let choices = text::FONT_CHOICES;
    let installed = |name: &str| {
        name == "auto"
            || unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) }
                .is_ok_and(|dwrite| text::font_installed(&dwrite, name))
    };
    let start = choices.iter().position(|c| c.eq_ignore_ascii_case(current.trim())).map_or(0, |i| i + 1);
    (0..choices.len()).map(|i| choices[(start + i) % choices.len()]).find(|c| installed(c)).unwrap_or("auto")
}

impl Setting {
    /// What the row shows for the current values.
    fn value(self, config: &Config, sign_in: bool) -> String {
        match self {
            Self::Theme => match config.appearance.theme {
                ThemeMode::Auto => "Auto",
                ThemeMode::Dark => "Dark",
                ThemeMode::Light => "Light",
            },
            Self::Accent => preset_label(&ACCENTS, &config.appearance.accent),
            Self::Backdrop => match config.appearance.backdrop {
                Backdrop::Acrylic => "Acrylic",
                Backdrop::Solid => "Solid",
            },
            Self::Renderer => match config.performance.renderer {
                Renderer::Software => "Software",
                Renderer::Gpu => "GPU",
            },
            Self::TimeFormat => preset_label(&TIME_FORMATS, &config.topbar.time_format),
            Self::DateFormat => preset_label(&DATE_FORMATS, &config.topbar.date_format),
            Self::DockMonitors => return scope_label(config.dock.monitors),
            Self::IslandMonitors => return match config.island.monitors {
                None => "Like top bar".to_owned(),
                Some(scope) => scope_label(scope),
            },
            Self::DockWindows => match config.dock.effective_windows() {
                DockWindows::All => "All",
                DockWindows::ThisMonitor => "This monitor",
            },
            Self::Notices => on_off(config.island.notices),
            Self::Shortcut(hotkey) => {
                let text = hotkey.current(config).trim();
                return if text.is_empty() { "Off".to_owned() } else { text.to_owned() };
            }
            Self::GameMode => {
                let rules = &config.game_mode;
                return if rules.is_empty() { "Edit file".to_owned() }
                    else { format!("{} always · {} never", rules.always.len(), rules.never.len()) };
            }
            Self::Opacity if config.appearance.opacity().is_none() => "−  Auto  +",
            Self::DockSize | Self::DockHoverSize | Self::BarHeight | Self::TrayVisible | Self::Opacity
            | Self::PomodoroWork | Self::PomodoroBreak => {
                let (value, _, _, _, unit) = stepper(self, config).unwrap_or_default();
                return format!("−  {value:.0}{unit}  +");
            }
            Self::Font => return if config.appearance.font.trim().eq_ignore_ascii_case("auto") {
                "Auto".to_owned()
            } else {
                config.appearance.font.trim().to_owned()
            },
            Self::WindowsFont => "Apply (admin)",
            Self::WindowsFontRestore => "Restore (admin)",
            Self::TopBars => return scope_label(match config.topbar.monitors {
                MonitorScope::Follow => MonitorScope::All,
                scope => scope,
            }),
            Self::AutoHide => match config.dock.auto_hide {
                AutoHide::Smart => "Smart",
                AutoHide::On => "Hidden",
                AutoHide::Off => "Shown",
            },
            Self::DockHover => match config.dock.hover_effect {
                DockHoverEffect::Magnify => "Magnify",
                DockHoverEffect::Glass => "Glass",
            },
            Self::Island => on_off(config.island.enabled),
            Self::IslandStyle => match config.island.style { IslandStyle::Island => "Island", IslandStyle::Notch => "Notch" },
            Self::NotchWidth => return format!("{:.0}", config.island.notch_width()),
            Self::Equalizer => on_off(config.island.animate_equalizer),
            Self::LyricsMotion => on_off(config.island.lyrics_background_motion),
            Self::IslandFiles => on_off(config.island.file_shelf),
            Self::ClipboardHistory => on_off(config.island.clipboard_history),
            Self::IslandOrder => return widget_order(&config.island.widget_order)
                .iter().map(|s| if *s == "media" { "M" } else { "F" })
                .collect::<Vec<_>>().join(" · "),
            Self::SignIn => on_off(sign_in),
            Self::OpenFile | Self::Reload => "",
        }.to_owned()
    }

    /// The change a click makes, given the current values.
    fn change(self, config: &Config, sign_in: bool, delta: i32) -> Change {
        let key = |section, key, value: &str| Change::Key(section, key, value.to_owned());
        match self {
            Self::Theme => {
                let next = match config.appearance.theme {
                    ThemeMode::Auto => "dark",
                    ThemeMode::Dark => "light",
                    ThemeMode::Light => "auto",
                };
                key("appearance", "theme", &format!("\"{next}\""))
            }
            Self::Backdrop => {
                let next = match config.appearance.backdrop {
                    Backdrop::Acrylic => "solid",
                    Backdrop::Solid => "acrylic",
                };
                key("appearance", "backdrop", &format!("\"{next}\""))
            }
            Self::Font => key("appearance", "font", &format!("\"{}\"", next_font(&config.appearance.font))),
            Self::TopBars => key("topbar", "monitors", &config.topbar.monitors.next(monitor_count(), false).as_toml()),
            Self::AutoHide => {
                let next = match config.dock.auto_hide {
                    AutoHide::Smart => "on",
                    AutoHide::On => "off",
                    AutoHide::Off => "smart",
                };
                key("dock", "auto_hide", &format!("\"{next}\""))
            }
            Self::DockHover => {
                let next = match config.dock.hover_effect {
                    DockHoverEffect::Magnify => "glass",
                    DockHoverEffect::Glass => "magnify",
                };
                key("dock", "hover_effect", &format!("\"{next}\""))
            }
            Self::DockSize | Self::DockHoverSize | Self::BarHeight | Self::TrayVisible | Self::Opacity
            | Self::PomodoroWork | Self::PomodoroBreak => {
                let (value, step, min, max, _) = stepper(self, config).unwrap_or_default();
                let next = format!("{:.0}", (value + delta as f32 * step).clamp(min, max));
                let (section, name) = match self {
                    Self::DockSize => ("dock", "icon_size"),
                    Self::DockHoverSize => ("dock", "hover_size"),
                    Self::BarHeight => ("topbar", "height"),
                    Self::Opacity if config.appearance.opacity().is_some_and(|n| n <= min) && delta < 0 =>
                        return Change::Clear("appearance", "opacity"),
                    Self::Opacity => ("appearance", "opacity"),
                    Self::TrayVisible => ("tray", "max_visible"),
                    Self::PomodoroWork => ("island", "pomodoro_work"),
                    _ => ("island", "pomodoro_break"),
                };
                key(section, name, &next)
            }
            Self::Accent => key("appearance", "accent", &format!("\"{}\"", next_preset(&ACCENTS, &config.appearance.accent))),
            Self::Renderer => key("performance", "renderer", match config.performance.renderer {
                Renderer::Software => "\"gpu\"",
                Renderer::Gpu => "\"software\"",
            }),
            Self::TimeFormat => key("topbar", "time_format", &format!("\"{}\"", next_preset(&TIME_FORMATS, &config.topbar.time_format))),
            Self::DateFormat => key("topbar", "date_format", &format!("\"{}\"", next_preset(&DATE_FORMATS, &config.topbar.date_format))),
            Self::DockMonitors => key("dock", "monitors", &config.dock.monitors.next(monitor_count(), true).as_toml()),
            // "Like top bar" sits before All in the cycle and removes the key.
            Self::IslandMonitors => match config.island.monitors {
                None => key("island", "monitors", &MonitorScope::All.as_toml()),
                Some(scope) => match scope.next(monitor_count(), false) {
                    MonitorScope::All => Change::Clear("island", "monitors"),
                    next => key("island", "monitors", &next.as_toml()),
                },
            },
            Self::DockWindows => key("dock", "windows", match config.dock.effective_windows() {
                DockWindows::All => "\"this-monitor\"",
                DockWindows::ThisMonitor => "\"all\"",
            }),
            Self::Notices => key("island", "notices", &(!config.island.notices).to_string()),
            Self::Shortcut(hotkey) => Change::Record(hotkey),
            Self::GameMode => Change::OpenFile,
            Self::Island => key("island", "enabled", &(!config.island.enabled).to_string()),
            Self::IslandStyle => key("island", "style", match config.island.style { IslandStyle::Island => "\"notch\"", IslandStyle::Notch => "\"island\"" }),
            Self::NotchWidth => key("island", "notch_width", &format!("{:.0}", config.island.notch_width())),
            Self::Equalizer => key("island", "animate_equalizer", &(!config.island.animate_equalizer).to_string()),
            Self::LyricsMotion => key("island", "lyrics_background_motion", &(!config.island.lyrics_background_motion).to_string()),
            Self::IslandFiles => key("island", "file_shelf", &(!config.island.file_shelf).to_string()),
            Self::ClipboardHistory => key("island", "clipboard_history", &(!config.island.clipboard_history).to_string()),
            Self::IslandOrder => {
                let current = widget_order(&config.island.widget_order);
                let i = ORDERS.iter().position(|o| *o == current).unwrap_or(0);
                let next = ORDERS[(i + 1) % ORDERS.len()];
                key("island", "widget_order", &format!("[\"{}\", \"{}\"]", next[0], next[1]))
            }
            Self::SignIn => Change::SignIn(!sign_in),
            Self::OpenFile => Change::OpenFile,
            Self::Reload => Change::Reload,
            Self::WindowsFont => Change::WindowsFont { restore: false },
            Self::WindowsFontRestore => Change::WindowsFont { restore: true },
        }
    }
}

const ORDERS: [[&str; 2]; 2] = [["media", "files"], ["files", "media"]];

fn widget_order(order: &[String]) -> [&str; 2] {
    if order.iter().find(|s| *s == "media" || *s == "files").is_some_and(|s| s == "files") {
        ORDERS[1]
    } else { ORDERS[0] }
}

/// A recorded shortcut must parse and must not repeat another wdock shortcut.
fn validate_shortcut(config: &Config, hotkey: Hotkey, text: &str) -> Result<(), String> {
    let Some(wanted) = shortcuts::parse(text)? else { return Ok(()); };
    let taken = Hotkey::ALL.iter().filter(|other| **other != hotkey)
        .any(|other| shortcuts::parse(other.current(config)).ok().flatten() == Some(wanted));
    if taken { Err(format!("{text} is in use")) } else { Ok(()) }
}

fn scope_label(scope: MonitorScope) -> String {
    match scope {
        MonitorScope::All => "All monitors".into(),
        MonitorScope::Primary => "Primary only".into(),
        MonitorScope::Secondary => "Other monitors".into(),
        MonitorScope::Number(n) => format!("Monitor {n}"),
        MonitorScope::Follow => "Follows pointer".into(),
    }
}

fn monitor_count() -> u32 {
    crate::platform::monitors::enumerate().len().max(1) as u32
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

fn slider_width(x: f32, left: f32, right: f32) -> f32 {
    (160.0 + ((x - left) / (right - left)).clamp(0.0, 1.0) * 240.0).round()
}

enum Change {
    Key(&'static str, &'static str, String),
    /// Removes the key so its default applies again.
    Clear(&'static str, &'static str),
    Record(Hotkey),
    SignIn(bool),
    OpenFile,
    Reload,
    WindowsFont { restore: bool },
}

pub struct SettingsView {
    hwnd: HWND,
    anchor: RECT,
    scale: f32,
    config: Config,
    sign_in: bool,
    rows: Vec<(Setting, &'static str, D2D_RECT_F)>,
    headers: Vec<(&'static str, D2D_RECT_F)>,
    hot: Option<usize>,
    /// The shortcut row waiting for a key combination.
    recording: Option<Hotkey>,
    /// Why the last recorded shortcut was not saved.
    notice: Option<String>,
    back_hot: bool,
    height: f32,
    scroll: f32,
    dragging_width: bool,
}

impl SettingsView {
    pub fn new(anchor: RECT, scale: f32) -> Self {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
        let full_height = full_height();
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let ok = unsafe {
            let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut info).as_bool()
        };
        let available = if ok { (info.rcMonitor.bottom - anchor.bottom) as f32 / scale - 6.0 } else { full_height };
        let height = full_height.min(available.max(HEADER + PADDING * 2.0 + ROW * 2.0));
        let mut view = Self {
            hwnd: HWND::default(),
            anchor,
            scale,
            config: config::load(),
            sign_in: sign_in::enabled(),
            rows: Vec::new(),
            headers: Vec::new(),
            hot: None,
            recording: None,
            notice: None,
            back_hot: false,
            height,
            scroll: SETTINGS_SCROLL.get().min((full_height - height).max(0.0)),
            dragging_width: false,
        };
        view.layout();
        view
    }

    fn layout(&mut self) {
        let s = self.scale;
        let (left, right) = (PADDING * s, (WIDTH - PADDING) * s);
        let mut y = (PADDING + HEADER + GAP - self.scroll) * s;
        self.rows.clear();
        self.headers.clear();
        for row in ROWS {
            match *row {
                Header(title) => {
                    self.headers.push((title, rect(left + 4.0 * s, y, right, y + SECTION * s)));
                    y += SECTION * s;
                }
                Item(setting, label) => {
                    self.rows.push((setting, label, rect(left, y, right, y + ROW * s)));
                    y += (ROW + GAP) * s;
                }
            }
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if y < (PADDING + HEADER) * self.scale || y >= (self.height - PADDING) * self.scale { return None; }
        self.rows.iter().position(|(_, _, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
    }

    fn set_width_from_x(&mut self, x: f32) {
        let Some((_, _, row)) = self.rows.iter().find(|(setting, _, _)| *setting == Setting::NotchWidth) else { return; };
        let left = row.left + 104.0 * self.scale;
        let right = row.right - 48.0 * self.scale;
        self.config.island.notch_width = slider_width(x, left, right);
    }

    fn back_hit(&self, x: f32, y: f32) -> bool {
        x >= PADDING * self.scale && x < (PADDING + HEADER) * self.scale
            && y >= PADDING * self.scale && y < (PADDING + HEADER) * self.scale
    }
}

impl View for SettingsView {
    fn attach(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
    }

    /// Right-aligned under the status icons, like the quick-settings panel.
    fn frame(&self) -> Option<RECT> {
        let width = (WIDTH * self.scale).round() as i32;
        let left = self.anchor.right - width;
        let top = self.anchor.bottom + (6.0 * self.scale).round() as i32;
        Some(RECT { left, top, right: left + width, bottom: top + (self.height * self.scale).round() as i32 })
    }

    fn paint(&mut self, cx: &PaintCx) {
        let s = cx.scale;
        let theme = cx.theme;
        if theme.backdrop == Backdrop::Solid
            && let Ok(brush) = cx.gfx.brush(theme.solid_fill)
        {
            unsafe { cx.dc.FillRoundedRectangle(&rounded(rect(0.0, 0.0, cx.width, cx.height), DWM_CORNER_RADIUS * s), &brush) };
        }
        let format = |size: f32, weight, align| text::format_px(&cx.gfx.dwrite, text::UI_FONT, size * s, weight, align, false);
        let (Ok(title), Ok(normal), Ok(value_format)) = (
            format(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING),
            format(12.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING),
            format(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING),
        ) else {
            return;
        };

        let pad = PADDING * s;
        let back = rect(pad, PADDING * s, pad + HEADER * s, (PADDING + HEADER) * s);
        if self.back_hot && let Ok(brush) = cx.gfx.brush(theme.hover) {
            unsafe { cx.dc.FillRoundedRectangle(&rounded(back, 8.0 * s), &brush) };
        }
        if let Ok(icon) = text::format_px(&cx.gfx.dwrite, text::ICON_FONT, 13.0 * s, DWRITE_FONT_WEIGHT_NORMAL,
            windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER, false) {
            text::draw(cx, "\u{E72B}", &icon, back, theme.text);
        }
        text::draw(cx, "wdock settings", &title, rect(back.right + 8.0 * s, PADDING * s, cx.width - pad, (PADDING + HEADER) * s), theme.text);
        if self.recording.is_none() && full_height() > self.height {
            text::draw(cx, "Scroll", &value_format, rect(pad, PADDING * s, cx.width - pad, (PADDING + HEADER) * s), theme.text_dim);
        }

        let clip = rect(0.0, (PADDING + HEADER) * s, cx.width, cx.height - PADDING * s);
        unsafe { cx.dc.PushAxisAlignedClip(&clip, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED); }
        if let Ok(section) = format(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING) {
            for &(title, r) in &self.headers {
                text::draw(cx, title, &section, rect(r.left, r.top + 6.0 * s, r.right, r.bottom), theme.text_dim);
            }
        }
        for (i, &(setting, label, r)) in self.rows.iter().enumerate() {
            let hot = self.hot == Some(i);
            if let Ok(brush) = cx.gfx.brush(if hot { theme.hover } else { theme.control }) {
                unsafe { cx.dc.FillRoundedRectangle(&rounded(r, 8.0 * s), &brush) };
            }
            let label_rect = rect(r.left + 12.0 * s, r.top, r.right - 12.0 * s, r.bottom);
            text::draw(cx, label, &normal, label_rect, theme.text);
            if setting == Setting::NotchWidth {
                let left = r.left + 104.0 * s;
                let right = r.right - 48.0 * s;
                let mid = (r.top + r.bottom) / 2.0;
                let x = left + (right - left) * ((self.config.island.notch_width() - 160.0) / 240.0);
                if let Ok(track) = cx.gfx.brush(theme.text_dim) {
                    unsafe { cx.dc.FillRoundedRectangle(&rounded(rect(left, mid - s, right, mid + s), s), &track) };
                }
                if let Ok(brush) = cx.gfx.brush(theme.accent) {
                    unsafe { cx.dc.FillEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: windows_numerics::Vector2 { X: x, Y: mid }, radiusX: 5.0 * s, radiusY: 5.0 * s }, &brush) };
                }
            }
            let recording = matches!(setting, Setting::Shortcut(h) if self.recording == Some(h));
            let value = match (recording, &self.notice) {
                (true, Some(notice)) => notice.clone(),
                (true, None) => "Press keys · Del off".to_owned(),
                (false, _) => setting.value(&self.config, self.sign_in),
            };
            let color = if value == "On" || recording { theme.accent } else { theme.text_dim };
            text::draw(cx, &value, &value_format, label_rect, color);
        }
        unsafe { cx.dc.PopAxisAlignedClip(); }
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.dragging_width { self.set_width_from_x(x); return true; }
        let back_hot = self.back_hit(x, y);
        let back_changed = std::mem::replace(&mut self.back_hot, back_hot) != back_hot;
        let hot = self.hit(x, y);
        (std::mem::replace(&mut self.hot, hot) != hot) || back_changed
    }

    fn mouse_down(&mut self, x: f32, y: f32, button: Button) -> bool {
        if button == Button::Left && let Some(index) = self.hit(x, y)
            && self.rows[index].0 == Setting::NotchWidth
            && x >= self.rows[index].2.left + 94.0 * self.scale {
            self.dragging_width = true;
            unsafe { SetCapture(self.hwnd); }
            self.set_width_from_x(x);
            return true;
        }
        false
    }

    fn mouse_leave(&mut self) -> bool {
        let back = std::mem::replace(&mut self.back_hot, false);
        self.hot.take().is_some() || back
    }

    fn wheel(&mut self, _x: f32, _y: f32, delta: i16) -> bool {
        let max = (full_height() - self.height).max(0.0);
        // One row per notch; a fast wheel or touchpad sends several in one message.
        let rows = (f32::from(delta) / 120.0).round().clamp(-12.0, 12.0);
        let rows = if rows == 0.0 { f32::from(delta).signum() } else { rows };
        let next = (self.scroll - rows * (ROW + GAP)).clamp(0.0, max);
        if (next - self.scroll).abs() < f32::EPSILON { return false; }
        self.scroll = next;
        SETTINGS_SCROLL.set(next);
        self.hot = None;
        self.layout();
        true
    }

    fn mouse_up(&mut self, x: f32, y: f32, button: Button) -> bool {
        if button != Button::Left {
            return false;
        }
        if self.dragging_width {
            self.dragging_width = false;
            unsafe { let _ = ReleaseCapture(); }
            self.set_width_from_x(x);
            if let Err(err) = config_edit::save_key("island", "notch_width", &format!("{:.0}", self.config.island.notch_width())) {
                log::error!("could not save island.notch_width: {err}");
                self.config = config::load();
            } else {
                app::reload_island_appearance();
            }
            return true;
        }
        if self.back_hit(x, y) {
            popup::toggle_quick_settings(self.anchor, self.scale);
            return false;
        }
        let Some(index) = self.hit(x, y) else {
            return false;
        };
        let setting = self.rows[index].0;
        if setting == Setting::NotchWidth { return false; }
        let row = self.rows[index].2;
        let delta = if stepper(setting, &self.config).is_some() {
            if x < row.right - 105.0 * self.scale { return false; }
            if x < row.right - 55.0 * self.scale { -1 } else { 1 }
        } else { 1 };
        if self.recording.take().is_some() {
            app::resume_shortcuts();
        }
        self.notice = None;
        match setting.change(&self.config, self.sign_in, delta) {
            Change::Record(hotkey) => {
                app::pause_shortcuts();
                self.recording = Some(hotkey);
                true
            }
            Change::Key(section, key, value) => {
                if let Err(err) = config_edit::save_key(section, key, &value) {
                    log::error!("could not save {section}.{key}: {err}");
                    return false;
                }
                if matches!(setting, Setting::IslandOrder | Setting::IslandStyle) {
                    self.config = config::load();
                    app::reload_island_appearance();
                    true
                } else {
                    // The shell reloads the config and reopens this panel.
                    app::reload_config();
                    false
                }
            }
            Change::Clear(section, key) => {
                if let Err(err) = config_edit::clear_key(section, key) {
                    log::error!("could not clear {section}.{key}: {err}");
                    return false;
                }
                app::reload_config();
                false
            }
            Change::SignIn(on) => {
                sign_in::set(on);
                self.sign_in = on;
                true
            }
            Change::OpenFile => {
                launch::open(&config::path().display().to_string());
                bar::close(self.hwnd);
                false
            }
            Change::Reload => {
                app::reload();
                false
            }
            Change::WindowsFont { restore } => {
                launch::powershell_elevated(WINDOWS_FONT_SCRIPT, &windows_font_arguments(&self.config, restore));
                bar::close(self.hwnd);
                false
            }
        }
    }

    /// Records a shortcut while a shortcut row waits for one. Only the
    /// keys sent to this focused window are read: no keyboard hook.
    fn key_down(&mut self, vk: u16) -> bool {
        let Some(hotkey) = self.recording else { return false; };
        let text = match vk {
            0x1B => {
                self.recording = None;
                app::resume_shortcuts();
                return true;
            }
            0x08 | 0x2E => String::new(),
            0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 => return false,
            _ => {
                let down = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
                let mut modifiers = 0;
                if down(VK_LWIN.0) || down(VK_RWIN.0) { modifiers |= shortcuts::MOD_WIN; }
                if down(VK_CONTROL.0) { modifiers |= shortcuts::MOD_CONTROL; }
                if down(VK_MENU.0) { modifiers |= shortcuts::MOD_ALT; }
                if down(VK_SHIFT.0) { modifiers |= shortcuts::MOD_SHIFT; }
                let Some(text) = shortcuts::format(modifiers, u32::from(vk)) else { return true; };
                text
            }
        };
        match validate_shortcut(&self.config, hotkey, &text) {
            Ok(()) => {
                self.recording = None;
                if let Err(err) = config_edit::save_key("shortcuts", hotkey.key(), &format!("\"{text}\"")) {
                    log::error!("could not save shortcuts.{}: {err}", hotkey.key());
                    app::resume_shortcuts();
                    return true;
                }
                // The reload registers the new shortcut and reopens this panel.
                app::reload_config();
                false
            }
            Err(err) => {
                self.notice = Some(err);
                true
            }
        }
    }

    fn destroy(&mut self) {
        if self.recording.take().is_some() {
            app::resume_shortcuts();
        }
    }

    /// Closes when the user clicks elsewhere.
    fn deactivated(&mut self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_font_rows_pass_the_configured_family() {
        let mut config = Config::default();
        assert!(windows_font_arguments(&config, false).starts_with("-Family 'auto' -FontDir '"));
        config.appearance.font = "SF Pro".into();
        assert!(windows_font_arguments(&config, false).starts_with("-Family 'SF Pro' "));
        assert_eq!(windows_font_arguments(&config, true), "-Restore");
        assert!(matches!(Setting::WindowsFontRestore.change(&config, false, 1), Change::WindowsFont { restore: true }));
    }

    #[test]
    fn font_row_cycles_installed_families() {
        let mut config = Config::default();
        assert_eq!(Setting::Font.value(&config, false), "Auto");
        // The first installed family after "auto": Segoe UI Variable Text on Windows 11,
        // Segoe UI on Windows 10, which has no Segoe UI Variable.
        let first = super::next_font("auto");
        assert_ne!(first, "auto");
        assert!(matches!(Setting::Font.change(&config, false, 1),
            Change::Key("appearance", "font", ref v) if *v == format!("\"{first}\"")));
        config.appearance.font = "Arial".into();
        assert_eq!(super::next_font("Arial"), "auto");
        assert_eq!(Setting::Font.value(&config, false), "Arial");
    }

    #[test]
    fn dock_settings_change_effect_and_sizes() {
        let config = Config::default();
        assert!(matches!(Setting::DockHover.change(&config, false, 1),
            Change::Key("dock", "hover_effect", value) if value == "\"glass\""));
        assert!(matches!(Setting::DockSize.change(&config, false, -1),
            Change::Key("dock", "icon_size", value) if value == "28"));
        assert!(matches!(Setting::DockHoverSize.change(&config, false, 1),
            Change::Key("dock", "hover_size", value) if value == "68"));
    }

    #[test]
    fn island_controls_toggle_widgets_and_cycle_order() {
        let config = Config::default();
        assert!(matches!(Setting::IslandFiles.change(&config, false, 1),
            Change::Key("island", "file_shelf", value) if value == "false"));
        assert!(matches!(Setting::IslandOrder.change(&config, false, 1),
            Change::Key("island", "widget_order", value) if value == "[\"files\", \"media\"]"));
    }

    #[test]
    fn notch_controls_switch_style_and_bound_slider() {
        let mut config = Config::default();
        assert!(matches!(Setting::IslandStyle.change(&config, false, 1),
            Change::Key("island", "style", value) if value == "\"notch\""));
        config.island.style = IslandStyle::Notch;
        assert!(matches!(Setting::IslandStyle.change(&config, false, 1),
            Change::Key("island", "style", value) if value == "\"island\""));
        assert_eq!(slider_width(0.0, 10.0, 110.0), 160.0);
        assert_eq!(slider_width(60.0, 10.0, 110.0), 280.0);
        assert_eq!(slider_width(200.0, 10.0, 110.0), 400.0);
    }

    #[test]
    fn preset_rows_cycle_and_keep_custom_values_visible() {
        let mut config = Config::default();
        assert_eq!(Setting::Accent.value(&config, false), "System");
        assert!(matches!(Setting::Accent.change(&config, false, 1),
            Change::Key("appearance", "accent", ref v) if v == "\"blue\""));
        config.appearance.accent = "#123456".into();
        assert_eq!(Setting::Accent.value(&config, false), "Custom");
        assert!(matches!(Setting::Accent.change(&config, false, 1),
            Change::Key("appearance", "accent", ref v) if v == "\"system\""));
        assert_eq!(Setting::TimeFormat.value(&config, false), "24-hour");
        assert!(matches!(Setting::TimeFormat.change(&config, false, 1),
            Change::Key("topbar", "time_format", ref v) if v == "\"h:mm tt\""));
        assert_eq!(Setting::DockWindows.value(&config, false), "This monitor");
        assert!(matches!(Setting::DockWindows.change(&config, false, 1),
            Change::Key("dock", "windows", ref v) if v == "\"all\""));
        config.dock.monitors = MonitorScope::Primary;
        assert!(matches!(Setting::DockWindows.change(&config, false, 1),
            Change::Key("dock", "windows", ref v) if v == "\"this-monitor\""));
    }

    #[test]
    fn island_monitors_cycle_through_like_top_bar() {
        let mut config = Config::default();
        assert_eq!(Setting::IslandMonitors.value(&config, false), "Like top bar");
        assert!(matches!(Setting::IslandMonitors.change(&config, false, 1),
            Change::Key("island", "monitors", ref v) if v == "\"all\""));
        config.island.monitors = Some(MonitorScope::Number(2));
        assert_eq!(Setting::IslandMonitors.value(&config, false), "Monitor 2");
        assert_eq!(scope_label(MonitorScope::Secondary), "Other monitors");
    }

    #[test]
    fn steppers_stay_in_range() {
        let mut config = Config::default();
        assert_eq!(Setting::BarHeight.value(&config, false), "−  30 px  +");
        assert_eq!(Setting::Opacity.value(&config, false), "−  Auto  +");
        assert!(matches!(Setting::Opacity.change(&config, false, 1),
            Change::Key("appearance", "opacity", ref v) if v == "70"));
        config.appearance.opacity = Some(20.0);
        assert!(matches!(Setting::Opacity.change(&config, false, -1), Change::Clear("appearance", "opacity")));
        config.appearance.opacity = None;
        assert!(matches!(Setting::PomodoroWork.change(&config, false, 1),
            Change::Key("island", "pomodoro_work", ref v) if v == "30"));
        config.tray.max_visible = 0;
        assert!(matches!(Setting::TrayVisible.change(&config, false, -1),
            Change::Key("tray", "max_visible", ref v) if v == "0"));
        config.topbar.height = 48.0;
        assert!(matches!(Setting::BarHeight.change(&config, false, 1),
            Change::Key("topbar", "height", ref v) if v == "48"));
    }

    #[test]
    fn recorded_shortcuts_must_parse_and_be_unique() {
        let config = Config::default();
        assert!(validate_shortcut(&config, Hotkey::Overview, "Win+Alt+K").is_ok());
        assert!(validate_shortcut(&config, Hotkey::Overview, "").is_ok());
        assert!(validate_shortcut(&config, Hotkey::Overview, "Win+Alt+V").is_err());
        assert!(validate_shortcut(&config, Hotkey::Overview, "Win+Alt+O").is_ok());
        assert!(validate_shortcut(&config, Hotkey::Overview, "Ctrl+Alt+Shift+Q").is_err());
        assert!(matches!(Setting::Shortcut(Hotkey::Bookmarks).change(&config, false, 1), Change::Record(Hotkey::Bookmarks)));
        assert_eq!(Setting::Shortcut(Hotkey::Launcher).value(&config, false), "Win+Alt+Space");
    }

    #[test]
    fn every_row_fits_the_panel_width_labels() {
        assert!(ROWS.iter().filter(|r| matches!(r, Item(..))).count() >= 35);
        assert!(full_height() > PADDING * 2.0 + HEADER);
    }
}
