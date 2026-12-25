//! Launcher search: what can be launched and how well it matches a query.
//!
//! Matching is case-insensitive and tiered: exact name, name prefix, word
//! prefix, acronym ("vsc" for Visual Studio Code), substring, then in-order
//! subsequence. How often the user launched something breaks ties, apps rank
//! above settings pages, and session commands need a deliberate match.

use std::collections::HashMap;

use crate::model::timers;
use crate::platform::session::SessionAction;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// `shell:AppsFolder\...`, a path or a URI handed to ShellExecute.
    App(String),
    /// `ms-settings:` page.
    Setting(String),
    Session(SessionAction),
    Tool(Tool),
    /// Calculator answer; Enter copies the text.
    Calc(String),
    /// An open window (raw HWND), to switch to.
    Window(isize),
    /// A typed URL or path, opened as is.
    Open(String),
    /// "> program args", run like Win+R.
    Run(String, String),
    /// Web search URL for the query.
    Web(String),
    /// A file or folder (whether it is a folder) from the user's folders or recent items.
    File(String, bool),
    /// Start or cancel a timer.
    Timer(timers::Action),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool { Bookmarks, Clipboard }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub target: Target,
}

impl Candidate {
    /// Key for usage statistics.
    pub fn usage_key(&self) -> String {
        match &self.target {
            Target::App(t) | Target::Setting(t) => t.to_lowercase(),
            Target::Session(action) => format!("session:{action:?}"),
            Target::Tool(tool) => format!("tool:{tool:?}"),
            Target::Calc(_) | Target::Window(_) | Target::Open(_) | Target::Run(..) | Target::Web(_) | Target::File(..) | Target::Timer(_) => String::new(),
        }
    }

    /// Typed or live results that are not ranked by usage.
    pub fn is_transient(&self) -> bool {
        matches!(self.target, Target::Calc(_) | Target::Window(_) | Target::Open(_) | Target::Run(..) | Target::Web(_) | Target::File(..) | Target::Timer(_))
    }
}

const SETTINGS: &[(&str, &str)] = &[
    ("Settings", "ms-settings:"),
    ("Display settings", "ms-settings:display"),
    ("Night light", "ms-settings:nightlight"),
    ("Sound settings", "ms-settings:sound"),
    ("Bluetooth & devices", "ms-settings:bluetooth"),
    ("Wi-Fi settings", "ms-settings:network-wifi"),
    ("Network & internet", "ms-settings:network"),
    ("VPN settings", "ms-settings:network-vpn"),
    ("Personalization", "ms-settings:personalization"),
    ("Background wallpaper", "ms-settings:personalization-background"),
    ("Colors and dark mode", "ms-settings:colors"),
    ("Installed apps", "ms-settings:appsfeatures"),
    ("Default apps", "ms-settings:defaultapps"),
    ("Startup apps", "ms-settings:startupapps"),
    ("Power & battery", "ms-settings:powersleep"),
    ("Storage", "ms-settings:storagesense"),
    ("Mouse settings", "ms-settings:mousetouchpad"),
    ("Keyboard and typing", "ms-settings:typing"),
    ("Language & region", "ms-settings:regionlanguage"),
    ("Date & time", "ms-settings:dateandtime"),
    ("Notifications", "ms-settings:notifications"),
    ("Privacy & security", "ms-settings:privacy"),
    ("Windows Update", "ms-settings:windowsupdate"),
    ("Accounts", "ms-settings:yourinfo"),
    ("Gaming and Game Mode", "ms-settings:gaming-gamemode"),
    ("Graphics settings", "ms-settings:display-advancedgraphics"),
    ("Multiple displays", "ms-settings:display"),
    ("About this PC", "ms-settings:about"),
    ("Scale and layout", "ms-settings:display"),
    ("HDR settings", "ms-settings:display-hdr"),
    ("Microphone and input", "ms-settings:sound"),
    ("Volume mixer", "ms-settings:apps-volume"),
    ("Sound devices", "ms-settings:sound-devices"),
    ("Printers & scanners", "ms-settings:printers"),
    ("Camera settings", "ms-settings:camera"),
    ("Touchpad", "ms-settings:devices-touchpad"),
    ("Pen and Windows Ink", "ms-settings:pen"),
    ("AutoPlay", "ms-settings:autoplay"),
    ("USB settings", "ms-settings:usb"),
    ("Mobile hotspot", "ms-settings:network-mobilehotspot"),
    ("Airplane mode", "ms-settings:network-airplanemode"),
    ("Ethernet settings", "ms-settings:network-ethernet"),
    ("Proxy settings", "ms-settings:network-proxy"),
    ("Data usage", "ms-settings:datausage"),
    ("Lock screen", "ms-settings:lockscreen"),
    ("Themes", "ms-settings:themes"),
    ("Fonts", "ms-settings:fonts"),
    ("Start menu settings", "ms-settings:personalization-start"),
    ("Taskbar settings", "ms-settings:taskbar"),
    ("Optional features", "ms-settings:optionalfeatures"),
    ("Apps for websites", "ms-settings:appsforwebsites"),
    ("Sign-in options", "ms-settings:signinoptions"),
    ("Email & accounts", "ms-settings:emailandaccounts"),
    ("Windows Backup", "ms-settings:backup"),
    ("Time zone", "ms-settings:dateandtime"),
    ("Clipboard settings", "ms-settings:clipboard"),
    ("Focus", "ms-settings:quiethours"),
    ("Multitasking and snap", "ms-settings:multitasking"),
    ("Nearby sharing", "ms-settings:crossdevice"),
    ("Recovery", "ms-settings:recovery"),
    ("Activation", "ms-settings:activation"),
    ("Troubleshoot", "ms-settings:troubleshoot"),
    ("For developers", "ms-settings:developers"),
    ("Accessibility", "ms-settings:easeofaccess"),
    ("Text size", "ms-settings:easeofaccess-display"),
    ("Mouse pointer and touch", "ms-settings:easeofaccess-mousepointer"),
    ("Narrator", "ms-settings:easeofaccess-narrator"),
    ("Magnifier", "ms-settings:easeofaccess-magnifier"),
    ("Captions", "ms-settings:easeofaccess-closedcaptioning"),
    ("Location privacy", "ms-settings:privacy-location"),
    ("Camera privacy", "ms-settings:privacy-webcam"),
    ("Microphone privacy", "ms-settings:privacy-microphone"),
    ("Windows Security", "windowsdefender:"),
    ("Game Bar", "ms-settings:gaming-gamebar"),
    ("Captures", "ms-settings:gaming-gamedvr"),
    ("Delivery Optimization", "ms-settings:delivery-optimization"),
];

const COMMANDS: &[(&str, SessionAction)] = &[
    ("Lock", SessionAction::Lock),
    ("Sleep", SessionAction::Sleep),
    ("Sign out", SessionAction::SignOut),
    ("Restart", SessionAction::Restart),
    ("Shut down", SessionAction::ShutDown),
    ("Reload wdock", SessionAction::ReloadWdock),
];

/// Settings pages and session commands, always searchable.
pub fn builtins() -> Vec<Candidate> {
    SETTINGS
        .iter()
        .map(|(name, uri)| Candidate { name: (*name).into(), target: Target::Setting((*uri).into()) })
        .chain(COMMANDS.iter().map(|(name, action)| Candidate { name: (*name).into(), target: Target::Session(*action) }))
        .chain([
            Candidate { name: "Bookmarks".into(), target: Target::Tool(Tool::Bookmarks) },
            Candidate { name: "Clipboard history".into(), target: Target::Tool(Tool::Clipboard) },
        ])
        .collect()
}

fn words(name: &str) -> impl Iterator<Item = &str> {
    name.split(|c: char| c.is_whitespace() || "-_.()&,:".contains(c)).filter(|w| !w.is_empty())
}

/// Match quality of `query` against `name`; both already lower-cased.
pub fn score(query: &str, name: &str) -> Option<i32> {
    if query.is_empty() {
        return None;
    }
    if name == query {
        return Some(1000);
    }
    if name.starts_with(query) {
        return Some(800 - (name.chars().count() - query.chars().count()).min(100) as i32);
    }
    if words(name).any(|w| w.starts_with(query)) {
        return Some(600);
    }
    let acronym: String = words(name).filter_map(|w| w.chars().next()).collect();
    if query.chars().count() >= 2 && acronym.starts_with(query) {
        return Some(500);
    }
    if let Some(position) = name.find(query) {
        return Some(400 - position.min(100) as i32);
    }
    // In-order subsequence, penalised by the gaps between matched characters.
    let mut gaps = 0;
    let mut last = None;
    let mut chars = name.char_indices();
    for q in query.chars() {
        let (index, _) = chars.by_ref().find(|&(_, c)| c == q)?;
        if let Some(prev) = last {
            gaps += index - prev - 1;
        }
        last = Some(index);
    }
    Some(200 - gaps.min(150) as i32)
}

/// Best matches for `query`, highest first. An empty query yields the most
/// used apps, then apps alphabetically.
pub fn search<'a>(query: &str, items: &'a [Candidate], usage: &HashMap<String, u32>, limit: usize) -> Vec<&'a Candidate> {
    let query = query.trim().to_lowercase();
    let uses = |c: &Candidate| usage.get(&c.usage_key()).copied().unwrap_or(0);

    if query.is_empty() {
        let mut apps: Vec<&Candidate> = items.iter().filter(|c| matches!(c.target, Target::App(_))).collect();
        apps.sort_by(|a, b| uses(b).cmp(&uses(a)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        apps.truncate(limit);
        return apps;
    }

    let mut scored: Vec<(i32, &Candidate)> = items
        .iter()
        .filter_map(|c| {
            let base = score(&query, &c.name.to_lowercase())?;
            let adjusted = match c.target {
                Target::App(_) => base,
                Target::Setting(_) => base - 60,
                Target::Tool(_) | Target::Window(_) => base,
                Target::Calc(_) | Target::Open(_) | Target::Run(..) | Target::Web(_) | Target::File(..) | Target::Timer(_) => base,
                // Never surface "Shut down" for a stray subsequence match.
                Target::Session(action) if action.needs_confirmation() && base < 600 => return None,
                Target::Session(_) => base - 40,
            };
            Some((adjusted + uses(c).min(20) as i32 * 8, c))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    // The Settings app and its "Settings" page open the same window; list a
    // settings page only when no app of the same name already matched.
    let app_names: Vec<String> = scored
        .iter()
        .filter(|(_, c)| matches!(c.target, Target::App(_)))
        .map(|(_, c)| c.name.to_lowercase())
        .collect();
    scored
        .into_iter()
        .filter(|(_, c)| !matches!(c.target, Target::Setting(_)) || !app_names.contains(&c.name.to_lowercase()))
        .take(limit)
        .map(|(_, c)| c)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> Candidate {
        Candidate { name: name.into(), target: Target::App(format!(r"shell:AppsFolder\{name}")) }
    }

    #[test]
    fn score_tiers() {
        assert_eq!(score("edge", "edge"), Some(1000));
        assert!(score("mic", "microsoft edge").unwrap() > score("edg", "microsoft edge").unwrap(), "prefix beats word prefix");
        assert_eq!(score("edg", "microsoft edge"), Some(600));
        assert_eq!(score("vsc", "visual studio code"), Some(500));
        assert!(score("soft", "microsoft edge").unwrap() >= 300);
        assert!(score("mse", "microsoft edge").unwrap() < 300, "subsequence ranks last");
        assert_eq!(score("xyz", "microsoft edge"), None);
    }

    #[test]
    fn apps_rank_above_settings_and_usage_breaks_ties() {
        let mut items = vec![app("Display Fusion"), app("Discord")];
        items.extend(builtins());
        let usage = HashMap::new();
        let results = search("dis", &items, &usage, 5);
        assert_eq!(results[0].name, "Discord", "shorter app name first on equal score");
        assert!(results.iter().position(|c| c.name == "Display settings").unwrap() > 1);

        let mut usage = HashMap::new();
        usage.insert(app("Display Fusion").usage_key(), 10);
        assert_eq!(search("dis", &items, &usage, 5)[0].name, "Display Fusion");
    }

    #[test]
    fn settings_page_named_like_an_app_is_not_listed_twice() {
        let mut items = vec![app("Settings")];
        items.extend(builtins());
        let results = search("set", &items, &HashMap::new(), 8);
        assert_eq!(results.iter().filter(|c| c.name == "Settings").count(), 1);
        assert!(matches!(results[0].target, Target::App(_)));
        assert!(results.iter().any(|c| c.name == "Sound settings"));
    }

    #[test]
    fn destructive_commands_need_a_real_match() {
        let items = builtins();
        let usage = HashMap::new();
        assert!(search("sdn", &items, &usage, 10).iter().all(|c| c.name != "Shut down"));
        assert_eq!(search("shut", &items, &usage, 10)[0].name, "Shut down");
        assert!(search("lk", &items, &usage, 10).iter().any(|c| c.name == "Lock"), "harmless commands match loosely");
    }

    #[test]
    fn local_tools_are_searchable_without_an_app_index() {
        let items = builtins();
        let usage = HashMap::new();
        assert_eq!(search("clipboard", &items, &usage, 1)[0].target, Target::Tool(Tool::Clipboard));
        assert_eq!(search("bookmark", &items, &usage, 1)[0].target, Target::Tool(Tool::Bookmarks));
        assert!(search("", &items, &usage, 8).is_empty());
    }

    #[test]
    fn empty_query_lists_most_used_apps() {
        let items = vec![app("Zoom"), app("Alpha"), app("Mid")];
        let mut usage = HashMap::new();
        usage.insert(items[0].usage_key(), 3);
        let names: Vec<_> = search("", &items, &usage, 2).iter().map(|c| c.name.clone()).collect();
        assert_eq!(names, ["Zoom", "Alpha"]);
    }
}
