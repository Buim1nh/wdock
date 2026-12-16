//! `%APPDATA%\wdock\config.toml`. The file is created from the commented
//! template on first run; missing keys fall back to the template's values.

use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

pub const DEFAULT_CONFIG: &str = include_str!("default_config.toml");

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub appearance: Appearance,
    pub performance: Performance,
    pub topbar: TopBarConfig,
    pub tray: TrayConfig,
    pub dock: DockConfig,
    pub island: IslandConfig,
    pub game_mode: GameModeConfig,
    pub shortcuts: ShortcutsConfig,
}

/// Per-app overrides for game mode, by executable name (`cs2.exe`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct GameModeConfig {
    /// Always game mode while in front, even windowed or borderless.
    pub always: Vec<String>,
    /// Never game mode, even full screen.
    pub never: Vec<String>,
}

impl GameModeConfig {
    /// `Some(true)` for `always`, `Some(false)` for `never`, matched on the
    /// file name without case; a listed name may leave out `.exe`.
    pub fn rule_for(&self, exe_path: &str) -> Option<bool> {
        let name = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path).as_bytes();
        let matches = |list: &[String]| {
            list.iter().any(|entry| {
                let entry = entry.trim().as_bytes();
                name.eq_ignore_ascii_case(entry)
                    || name.len() == entry.len() + 4
                        && name[..entry.len()].eq_ignore_ascii_case(entry)
                        && name[entry.len()..].eq_ignore_ascii_case(b".exe")
            })
        };
        if matches(&self.never) {
            Some(false)
        } else if matches(&self.always) {
            Some(true)
        } else {
            None
        }
    }

    pub fn is_empty(&self) -> bool {
        self.always.is_empty() && self.never.is_empty()
    }
}

/// Global shortcuts as text (`"Win+Alt+O"`); an empty string turns one off.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    pub launcher: String,
    pub overview: String,
    pub clipboard: String,
    pub bookmarks: String,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            launcher: "Win+Alt+Space".into(),
            overview: "Win+Alt+O".into(),
            clipboard: "Win+Alt+V".into(),
            bookmarks: "Win+Alt+J".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeMode,
    pub backdrop: Backdrop,
    /// UI font family; "auto" prefers SF Pro when installed, else Segoe UI Variable.
    pub font: String,
    /// "system" follows the Windows accent colour, "blue" is the classic
    /// wdock blue, or a "#RRGGBB" colour.
    pub accent: String,
    /// Percent of the backdrop tint that covers what is behind, 20-100;
    /// None keeps the theme's own (60 dark, 53 light).
    pub opacity: Option<f32>,
}

impl Appearance {
    pub fn opacity(&self) -> Option<f32> {
        self.opacity.filter(|n| n.is_finite()).map(|n| n.clamp(20.0, 100.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    Acrylic,
    Solid,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Performance {
    pub renderer: Renderer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    Software,
    Gpu,
}

/// Where a bar appears: `"all"`, `"primary"`, `"secondary"` (every monitor
/// but the primary) or `"2"`, a monitor counted left to right from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorScope {
    All,
    Primary,
    Secondary,
    Number(u32),
    /// Docks only: one dock, on the monitor where the pointer last reached
    /// the bottom edge. Top bars and the island treat it as `All`.
    Follow,
}

impl MonitorScope {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text.trim().to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "primary" => Self::Primary,
            "secondary" => Self::Secondary,
            "follow" => Self::Follow,
            n => Self::Number(n.parse().ok().filter(|n| *n >= 1)?),
        })
    }

    pub fn as_toml(self) -> String {
        match self {
            Self::All => "\"all\"".into(),
            Self::Primary => "\"primary\"".into(),
            Self::Secondary => "\"secondary\"".into(),
            Self::Follow => "\"follow\"".into(),
            Self::Number(n) => format!("\"{n}\""),
        }
    }

    /// Whether the monitor at `number` (1-based, left to right) is in scope.
    pub fn includes(self, primary: bool, number: u32) -> bool {
        match self {
            Self::All | Self::Follow => true,
            Self::Primary => primary,
            Self::Secondary => !primary,
            Self::Number(n) => n == number,
        }
    }

    /// The settings-panel cycle for `count` monitors; `follow` only for docks.
    pub fn next(self, count: u32, dock: bool) -> Self {
        let mut cycle = vec![Self::All, Self::Primary];
        if count > 1 {
            cycle.push(Self::Secondary);
            cycle.extend((1..=count).map(Self::Number));
            if dock {
                cycle.push(Self::Follow);
            }
        }
        let i = cycle.iter().position(|s| *s == self);
        cycle[i.map_or(0, |i| (i + 1) % cycle.len())]
    }
}

impl<'de> Deserialize<'de> for MonitorScope {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw { Text(String), Number(u32) }
        let text = match Raw::deserialize(deserializer)? {
            Raw::Text(text) => text,
            Raw::Number(n) => n.to_string(),
        };
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom(format!(
            "monitors = \"{text}\": use \"all\", \"primary\", \"secondary\", \"follow\" or a monitor number")))
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct TopBarConfig {
    pub height: f32,
    pub monitors: MonitorScope,
    pub date_format: String,
    pub time_format: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct TrayConfig {
    pub max_visible: usize,
    pub overflow: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct DockConfig {
    pub icon_size: f32,
    pub monitors: MonitorScope,
    /// Left out: each dock shows its own monitor's windows when there is a
    /// dock on every monitor, otherwise all windows (see `effective_windows`).
    pub windows: Option<DockWindows>,
    /// Hovered icons grow up to this factor; 1 turns magnification off.
    pub magnification: f32,
    pub hover_effect: DockHoverEffect,
    /// Hovered icon size in DIPs; None keeps the legacy magnification factor.
    pub hover_size: Option<f32>,
    pub auto_hide: AutoHide,
    pub pinned: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockHoverEffect {
    #[default]
    Magnify,
    Glass,
}

impl DockConfig {
    pub fn effective_windows(&self) -> DockWindows {
        self.windows.unwrap_or(match self.monitors {
            MonitorScope::All => DockWindows::ThisMonitor,
            _ => DockWindows::All,
        })
    }

    pub fn base_icon_size(&self) -> f32 {
        if self.icon_size.is_finite() { self.icon_size.clamp(16.0, 96.0) } else { 32.0 }
    }

    pub fn hover_icon_size(&self) -> f32 {
        let base = self.base_icon_size();
        let value = self.hover_size.filter(|n| n.is_finite()).unwrap_or_else(|| {
            let factor = if self.magnification.is_finite() { self.magnification.clamp(1.0, 3.0) } else { 2.0 };
            base * factor
        });
        value.clamp(base, (base * 3.0).min(192.0))
    }

    pub fn icon_render_size(&self) -> f32 {
        match self.hover_effect {
            DockHoverEffect::Magnify => self.hover_icon_size(),
            DockHoverEffect::Glass => self.base_icon_size(),
        }
    }

    /// Request a high-resolution shell icon once, then reuse it for hover.
    pub fn icon_source_size(&self, scale: f32) -> u32 {
        let scale = if scale.is_finite() { scale.max(1.0) } else { 1.0 };
        let needed = self.icon_render_size() * scale;
        if needed <= 128.0 { 128 } else if needed <= 256.0 { 256 } else { 512 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoHide {
    Off,
    On,
    /// Hide only while a window overlaps the dock.
    Smart,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct IslandConfig {
    pub enabled: bool,
    pub style: IslandStyle,
    pub notch_width: f32,
    /// Pomodoro focus length, minutes.
    pub pomodoro_work: u32,
    /// Pomodoro break length, minutes.
    pub pomodoro_break: u32,
    /// Briefly expand for brightness, power, network and audio-device changes.
    pub notices: bool,
    /// Animate the compact equalizer while media plays. DirectComposition
    /// plays the animation, so wdock itself does no work per frame.
    pub animate_equalizer: bool,
    pub lyrics_background_motion: bool,
    pub file_shelf: bool,
    /// Opt-in, memory-only text clipboard history.
    pub clipboard_history: bool,
    pub widget_order: Vec<String>,
    /// None follows `[topbar] monitors`.
    pub monitors: Option<MonitorScope>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IslandStyle { Island, Notch }

impl IslandConfig {
    pub fn notch_width(&self) -> f32 {
        if self.notch_width.is_finite() { self.notch_width.clamp(160.0, 400.0) } else { 200.0 }
    }
}

// Defaults are spelled out here rather than parsed from the template: serde's
// container-level `default` calls `Default::default()` eagerly, so parsing the
// template inside it would recurse. A test keeps the two in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockWindows {
    All,
    ThisMonitor,
}


impl Default for Appearance {
    fn default() -> Self {
        Self { theme: ThemeMode::Auto, backdrop: Backdrop::Acrylic, font: "auto".into(), accent: "system".into(), opacity: None }
    }
}

impl Default for Performance {
    fn default() -> Self {
        Self { renderer: Renderer::Software }
    }
}

impl Default for TopBarConfig {
    fn default() -> Self {
        Self {
            height: 30.0,
            monitors: MonitorScope::All,
            date_format: "ddd d MMM".into(),
            time_format: "HH:mm".into(),
        }
    }
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self { max_visible: 12, overflow: Vec::new() }
    }
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            icon_size: 32.0,
            monitors: MonitorScope::All,
            windows: None,
            magnification: 2.0,
            hover_effect: DockHoverEffect::Magnify,
            hover_size: None,
            auto_hide: AutoHide::Smart,
            pinned: [
                r"shell:AppsFolder\Microsoft.Windows.Explorer",
                r"shell:AppsFolder\MSEdge",
                r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
                r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

impl Default for IslandConfig {
    fn default() -> Self {
        Self {
            enabled: true, style: IslandStyle::Island, notch_width: 200.0,
            pomodoro_work: 25, pomodoro_break: 5, notices: true, animate_equalizer: true,
            file_shelf: true, clipboard_history: false, lyrics_background_motion: true,
            widget_order: vec!["media".into(), "files".into()],
            monitors: None,
        }
    }
}

pub fn path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(crate::paths::local_dir)
        .join("wdock")
        .join("config.toml")
}

/// Loads the config, writing the default template first if none exists.
/// A broken file is reported in the log and replaced by defaults in memory only.
pub fn load() -> Config {
    let path = path();
    if !path.exists() {
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, DEFAULT_CONFIG));
        match written {
            Ok(()) => log::info!("wrote default config to {}", path.display()),
            Err(err) => log::warn!("could not write default config: {err}"),
        }
    }

    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) => {
            log::warn!("could not read {}: {err}; using defaults", path.display());
            return Config::default();
        }
    };
    match toml::from_str(&text) {
        Ok(config) => config,
        Err(err) => {
            log::error!("invalid config {}: {err}; using defaults", path.display());
            Config::default()
        }
    }
}

/// Reads the config for a live reload. Unlike `load`, a file that does not
/// parse (often one still being edited) is an error, so the running config stays.
pub fn try_load() -> Result<Config, String> {
    let path = path();
    let text = fs::read_to_string(&path).map_err(|err| format!("could not read {}: {err}", path.display()))?;
    toml::from_str(&text).map_err(|err| format!("invalid config {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_mode_rules_match_exe_names() {
        let rules = GameModeConfig { always: vec!["cs2.exe".into(), "VALORANT".into()], never: vec!["vlc.exe".into()] };
        assert_eq!(rules.rule_for(r"C:\Games\cs2\bin\win64\cs2.exe"), Some(true));
        assert_eq!(rules.rule_for(r"D:\Riot\valorant.EXE"), Some(true));
        assert_eq!(rules.rule_for(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), Some(false));
        assert_eq!(rules.rule_for(r"C:\Apps\cs2.exe.bak"), None);
        assert_eq!(rules.rule_for(r"C:\Apps\xcs2.exe"), None);
        assert_eq!(rules.rule_for("cs2.exe"), Some(true));
    }

    #[test]
    fn template_matches_defaults() {
        let template: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        assert_eq!(template, Config::default());
    }

    #[test]
    fn monitor_scopes_parse_and_cycle() {
        let config: Config = toml::from_str("[topbar]\nmonitors = \"secondary\"\n[dock]\nmonitors = 2\n[island]\nmonitors = \"1\"").unwrap();
        assert_eq!(config.topbar.monitors, MonitorScope::Secondary);
        assert_eq!(config.dock.monitors, MonitorScope::Number(2));
        assert_eq!(config.island.monitors, Some(MonitorScope::Number(1)));
        assert!(toml::from_str::<Config>("[dock]\nmonitors = \"0\"").is_err());
        assert!(MonitorScope::Secondary.includes(false, 2) && !MonitorScope::Secondary.includes(true, 1));
        assert!(MonitorScope::Number(2).includes(true, 2) && !MonitorScope::Number(2).includes(false, 1));
        assert_eq!(MonitorScope::Primary.next(1, true), MonitorScope::All);
        assert_eq!(MonitorScope::Primary.next(2, false), MonitorScope::Secondary);
        assert_eq!(MonitorScope::Number(2).next(2, false), MonitorScope::All);
        assert_eq!(MonitorScope::Number(2).next(2, true), MonitorScope::Follow);
        assert_eq!(MonitorScope::Follow.next(2, true), MonitorScope::All);
        assert_eq!(MonitorScope::Number(5).next(2, false), MonitorScope::All);
    }

    #[test]
    fn opacity_is_optional_and_bounded() {
        assert_eq!(Config::default().appearance.opacity(), None);
        let config: Config = toml::from_str("[appearance]\nopacity = 5").unwrap();
        assert_eq!(config.appearance.opacity(), Some(20.0));
        let config: Config = toml::from_str("[appearance]\nopacity = 85").unwrap();
        assert_eq!(config.appearance.opacity(), Some(85.0));
    }

    #[test]
    fn dock_can_follow_the_pointer() {
        let config: Config = toml::from_str("[dock]\nmonitors = \"follow\"\n").unwrap();
        assert_eq!(config.dock.monitors, MonitorScope::Follow);
        assert_eq!(config.dock.effective_windows(), DockWindows::All);
    }

    #[test]
    fn docks_on_every_monitor_show_their_own_windows_by_default() {
        let config = Config::default();
        assert_eq!(config.dock.monitors, MonitorScope::All);
        assert_eq!(config.dock.effective_windows(), DockWindows::ThisMonitor);
        let primary: Config = toml::from_str("[dock]\nmonitors = \"primary\"\n").unwrap();
        assert_eq!(primary.dock.effective_windows(), DockWindows::All);
        let explicit: Config = toml::from_str("[dock]\nwindows = \"all\"\n").unwrap();
        assert_eq!(explicit.dock.effective_windows(), DockWindows::All);
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let config: Config = toml::from_str("[dock]\nicon_size = 64\n").unwrap();
        assert_eq!(config.dock.icon_size, 64.0);
        assert_eq!(config.topbar.time_format, "HH:mm");
        assert!(!config.dock.pinned.is_empty());
    }

    #[test]
    fn notch_settings_are_compatible_and_bounded() {
        let config: Config = toml::from_str("[island]\nstyle = 'notch'\nnotch_width = 900.0").unwrap();
        assert_eq!(config.island.style, IslandStyle::Notch);
        assert_eq!(config.island.notch_width(), 400.0);
        let legacy: Config = toml::from_str("[island]\nenabled = true").unwrap();
        assert_eq!(legacy.island.style, IslandStyle::Island);
        assert_eq!(legacy.island.notch_width(), 200.0);
    }

    #[test]
    fn dock_hover_sizes_are_bounded_and_preserve_legacy_factor() {
        let mut dock = DockConfig::default();
        assert_eq!(dock.base_icon_size(), 32.0);
        assert_eq!(dock.hover_icon_size(), 64.0);
        dock.magnification = 1.5;
        assert_eq!(dock.hover_icon_size(), 48.0);
        dock.hover_size = Some(400.0);
        assert_eq!(dock.hover_icon_size(), 96.0);
        dock.hover_size = Some(10.0);
        assert_eq!(dock.hover_icon_size(), 32.0);
        dock.hover_effect = DockHoverEffect::Glass;
        assert_eq!(dock.icon_render_size(), 32.0);
        assert_eq!(dock.icon_source_size(1.25), 128);
        dock.icon_size = f32::NAN;
        assert_eq!(dock.base_icon_size(), 32.0);
    }
}
