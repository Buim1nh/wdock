//! Apps that install each version into its own folder. Squirrel and the
//! updaters derived from it (Discord, Slack, GitHub Desktop) run from
//! `%LOCALAPPDATA%\<App>\app-1.2.3\<App>.exe` and delete the old folder after
//! an update, so a stored path to that executable dies with the next one.

use std::cell::LazyCell;
use std::fs;
use std::path::Path;

use windows::Win32::Storage::EnhancedStorage::{PKEY_Link_Arguments, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, SHCreateItemFromParsingName, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{HSTRING, Interface, PWSTR, Result, w};

/// Ordered by number, not by text: 1.0.10 is newer than 1.0.9, and a
/// pre-release is older than its release.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    numbers: Vec<u64>,
    release: bool,
    pre: Vec<(String, u64)>,
}

/// "app-1.2.3-beta4" into its family "app-" and version.
fn parse_folder(name: &str) -> Option<(&str, Version)> {
    let (family, rest) = name.split_at(name.find(|c: char| c.is_ascii_digit())?);
    let (core, pre) = rest.split_once('-').map_or((rest, None), |(core, pre)| (core, Some(pre)));
    let mut numbers = core.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u64>>>()?;
    // "win-64" or "build 2" is not a version; Squirrel's own "app-2" is.
    if numbers.len() < 2 && !family.eq_ignore_ascii_case("app-") {
        return None;
    }
    while numbers.len() > 1 && numbers.last() == Some(&0) {
        numbers.pop();
    }
    // "pythoncore-3.13-64": 3.13 and 3.14 live side by side, not one app updating.
    if pre.is_some_and(|p| !p.starts_with(|c: char| c.is_ascii_alphabetic())) {
        return None;
    }
    let pre_runs = pre.map(runs).unwrap_or_default();
    Some((family, Version { numbers, release: pre.is_none(), pre: pre_runs }))
}

/// "beta10" as [("beta", 10)], so that it sorts after "beta9".
fn runs(mut text: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    while !text.is_empty() {
        let word = text.find(|c: char| c.is_ascii_digit()).unwrap_or(text.len());
        let rest = &text[word..];
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        out.push((text[..word].to_lowercase(), rest[..digits].parse().unwrap_or(0)));
        text = &rest[digits..];
    }
    out
}

/// `root\folder\file` when `folder` is a version folder.
fn split(exe: &str) -> Option<(&str, &str, &str)> {
    let (dir, file) = exe.rsplit_once('\\')?;
    let (root, folder) = dir.rsplit_once('\\')?;
    parse_folder(folder)?;
    Some((root, folder, file))
}

pub fn is_versioned(exe: &str) -> bool {
    split(exe).is_some()
}

/// Whether two lower-cased paths are one app before and after an update, or
/// its launcher stub in the parent folder. Outside the folder Squirrel uses,
/// only its AppUserModelID tells an updating app from two versions installed
/// side by side.
pub fn same_app(a: &str, b: &str, aumid: Option<&str>) -> bool {
    if a == b {
        return true;
    }
    if !(is_versioned(a) || is_versioned(b)) {
        return false;
    }
    let base = |exe| match split(exe) {
        Some((root, _, file)) => Some((root, file)),
        None => exe.rsplit_once('\\'),
    };
    let Some((root, file)) = base(a) else { return false };
    base(b) == Some((root, file))
        && (aumid.is_some_and(is_squirrel_id)
            || root.rsplit_once('\\').is_some_and(|(parent, _)| parent.ends_with(r"\appdata\local")))
}

fn is_squirrel_id(aumid: &str) -> bool {
    aumid.get(..13).is_some_and(|p| p.eq_ignore_ascii_case("com.squirrel."))
}

#[derive(Debug, PartialEq, Eq)]
enum Pick {
    Found(String),
    Missing,
    Ambiguous,
}

/// The newest of `folders` named like `old`.
fn newest(old: &str, folders: &[String]) -> Pick {
    let Some((family, _)) = parse_folder(old) else { return Pick::Missing };
    let mut found: Vec<(Version, &String)> = folders
        .iter()
        .filter_map(|name| parse_folder(name).filter(|(f, _)| f.eq_ignore_ascii_case(family)).map(|(_, v)| (v, name)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    match found.as_slice() {
        [] => Pick::Missing,
        // "app-1.2" next to "app-1.2.0".
        [first, second, ..] if first.0 == second.0 => Pick::Ambiguous,
        [first, ..] => Pick::Found(first.1.clone()),
    }
}

/// A Start menu entry with an AppUserModelID, which updates do not change.
struct StartApp {
    id: String,
    /// Lower-cased.
    exe: String,
}

/// The AppUserModelID that starts the lower-cased `exe`, unless two could.
fn matching_id<'a>(exe: &str, apps: &'a [StartApp]) -> Option<&'a str> {
    let mut ids = apps.iter().filter(|a| same_app(&a.exe, exe, Some(&a.id))).map(|a| a.id.as_str());
    let first = ids.next()?;
    if ids.any(|id| !id.eq_ignore_ascii_case(first)) {
        log::info!("several Start menu apps run {exe}; not choosing one");
        return None;
    }
    Some(first)
}

/// Finds apps again whose version folder is gone. Lists the Start menu at
/// most once, and only when something needs it: that takes a while.
pub struct Finder {
    start_apps: LazyCell<Vec<StartApp>>,
}

impl Finder {
    pub fn new() -> Self {
        Self {
            start_apps: LazyCell::new(|| {
                start_apps().inspect_err(|err| log::warn!("listing the Start menu apps: {err}")).unwrap_or_default()
            }),
        }
    }

    /// `shell:AppsFolder\<AUMID>` for an executable in a version folder.
    pub fn durable(&self, exe: &str) -> Option<String> {
        if !is_versioned(exe) {
            return None;
        }
        matching_id(&exe.to_lowercase(), &self.start_apps).map(|id| format!(r"shell:AppsFolder\{id}"))
    }

    /// Where the app at `exe` is now, when its version folder is gone. `None`
    /// when `exe` is still there, or when there is no single clear answer.
    pub fn relocate(&self, exe: &str) -> Option<String> {
        let (root, folder, file) = split(exe)?;
        // A missing root is an uninstalled app or an absent drive.
        if Path::new(exe).exists() || !Path::new(root).is_dir() {
            return None;
        }
        let folders: Vec<String> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join(file).is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        let pick = newest(folder, &folders);
        // The newest folder dies with the next update too, so what is kept is
        // the app's own Start menu entry when it has one.
        if let Some(id) = self.durable(exe) {
            return Some(id);
        }
        match pick {
            Pick::Found(name) => Some(format!(r"{root}\{name}\{file}")),
            Pick::Missing => {
                log::warn!("{exe} is gone, and no other version of it was found");
                None
            }
            Pick::Ambiguous => {
                log::warn!("{exe} is gone, and several folders in {root} could replace it");
                None
            }
        }
    }
}

fn take_string(text: PWSTR) -> Option<String> {
    unsafe {
        let out = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        out.filter(|t| !t.is_empty())
    }
}

/// Start menu apps with a real AppUserModelID and an existing program that
/// they run without arguments.
fn start_apps() -> Result<Vec<StartApp>> {
    let folder: IShellItem = unsafe { SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)? };
    let entries: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems)? };
    let mut apps = Vec::new();
    loop {
        let mut batch = [None];
        let mut fetched = 0;
        if unsafe { entries.Next(&mut batch, Some(&mut fetched)) }.is_err() || fetched == 0 {
            break;
        }
        let Some(item) = batch[0].take() else { break };
        // Without an ID of its own a shortcut is listed by its path or URL.
        let Some(id) = unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) }.ok().and_then(take_string)
            .filter(|id| !id.contains(['\\', '/', ':'])) else { continue };
        let Ok(item) = item.cast::<IShellItem2>() else { continue };
        if unsafe { item.GetString(&PKEY_Link_Arguments) }.ok().and_then(take_string).is_some() {
            continue;
        }
        let Some(exe) = unsafe { item.GetString(&PKEY_Link_TargetParsingPath) }.ok().and_then(take_string) else { continue };
        if Path::new(&exe).is_file() {
            apps.push(StartApp { id, exe: exe.to_lowercase() });
        }
    }
    Ok(apps)
}

/// `shell:AppsFolder\com.squirrel...`: always a desktop program, never a package.
pub fn is_squirrel_target(target: &str) -> bool {
    target.rsplit_once('\\').is_some_and(|(folder, id)| folder.eq_ignore_ascii_case("shell:AppsFolder") && is_squirrel_id(id))
}

/// The program behind a `shell:AppsFolder` item.
pub fn program_of(target: &str) -> Option<String> {
    let item: IShellItem2 = unsafe { SHCreateItemFromParsingName(&HSTRING::from(target), None) }.ok()?;
    unsafe { item.GetString(&PKEY_Link_TargetParsingPath) }.ok().and_then(take_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(old: &str, folders: &[&str]) -> Pick {
        newest(old, &folders.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>())
    }

    fn app(id: &str, exe: &str) -> StartApp {
        StartApp { id: id.into(), exe: exe.into() }
    }

    #[test]
    fn newest_version_is_chosen_by_number() {
        assert_eq!(pick("app-1.0.8", &["app-1.0.9", "app-1.0.10", "app-1.0.2"]), Pick::Found("app-1.0.10".into()));
        assert_eq!(pick("app-3.6.5", &["app-3.6.10", "App-3.6.7"]), Pick::Found("app-3.6.10".into()));
        assert_eq!(pick("1.2.3", &["1.9", "1.10"]), Pick::Found("1.10".into()));
        assert_eq!(pick("app-1.0", &["app-2.0.0-beta9", "app-2.0.0-beta10"]), Pick::Found("app-2.0.0-beta10".into()));
        assert_eq!(pick("app-1.0", &["app-2.0.0-beta10", "app-2.0.0"]), Pick::Found("app-2.0.0".into()));
    }

    #[test]
    fn only_folders_named_alike_are_considered() {
        let discord = ["app-1.0.9275", "phoenix-2.0.101652", "phoenix-2.0.101989", "packages"];
        assert_eq!(pick("phoenix-2.0.101321", &discord), Pick::Found("phoenix-2.0.101989".into()));
        assert_eq!(pick("app-1.0.9265", &discord), Pick::Found("app-1.0.9275".into()));
        assert_eq!(pick("canary-1.0", &discord), Pick::Missing);
        assert_eq!(pick("app-1.0", &[]), Pick::Missing);
    }

    #[test]
    fn equal_versions_are_ambiguous() {
        assert_eq!(pick("app-1.0", &["app-1.2", "app-1.2.0"]), Pick::Ambiguous);
        assert_eq!(pick("app-1.0", &["app-1.2", "app-1.2.0", "app-1.3"]), Pick::Found("app-1.3".into()));
    }

    #[test]
    fn ordinary_folders_are_not_versions() {
        for path in [
            r"c:\program files (x86)\steam\bin\cef\cef.win64\steamwebhelper.exe",
            r"c:\riot games\riot client\riotclientelectron\riot client.exe",
            r"c:\users\a\appdata\local\python\pythoncore-3.13-64\python.exe",
            r"c:\apps\win-64\app.exe",
            r"c:\apps\app-backup\app.exe",
            r"c:\apps\app-99999999999999999999999\app.exe",
            "app.exe",
        ] {
            assert!(!is_versioned(path), "{path}");
        }
        assert!(is_versioned(r"c:\users\a\appdata\local\discord\phoenix-2.0.101321\discord.exe"));
    }

    #[test]
    fn an_update_keeps_the_app_but_not_side_by_side_installs() {
        let old = r"c:\users\a\appdata\local\discord\app-1.0.1\discord.exe";
        assert!(same_app(old, r"c:\users\a\appdata\local\discord\phoenix-2.0.5\discord.exe", None));
        assert!(same_app(r"c:\users\a\appdata\local\discord\discord.exe", old, None));
        assert!(!same_app(old, r"c:\users\a\appdata\local\discord\app-1.0.2\update.exe", None));
        assert!(!same_app(old, r"c:\users\a\appdata\local\discordptb\app-1.0.1\discord.exe", None));
        let blender = [r"d:\tools\blender-4.1\blender.exe", r"d:\tools\blender-4.2\blender.exe"];
        assert!(!same_app(blender[0], blender[1], None));
        assert!(same_app(r"d:\x\app-1.0\x.exe", r"d:\x\app-2.0\x.exe", Some("com.squirrel.X.X")));
    }

    #[test]
    fn start_menu_id_must_be_the_only_one() {
        let exe = r"c:\users\a\appdata\local\discord\phoenix-2.0.5\discord.exe";
        let stub = r"c:\users\a\appdata\local\discord\discord.exe";
        let other = app("MSEdge", r"c:\edge\msedge.exe");
        let id = "com.squirrel.Discord.Discord";
        assert_eq!(matching_id(exe, &[app(id, stub), other]), Some(id));
        assert_eq!(matching_id(exe, &[app(id, stub), app("com.squirrel.discord.discord", exe)]), Some(id));
        assert_eq!(matching_id(exe, &[app(id, stub), app("Discord.Other", exe)]), None);
        assert_eq!(matching_id(exe, &[]), None);
    }

    #[test]
    fn relocates_on_disk() {
        let root = std::env::temp_dir().join(format!("wdock-app-versions-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let place = |folder: &str, file: &str| {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join(file), "").unwrap();
        };
        let path = |rest: &str| format!(r"{}\{rest}", root.display());
        place("app-1.0.9", "x.exe");
        place("app-1.0.10", "x.exe");
        // Still downloading: no executable yet.
        place("app-1.0.11", "x.partial");
        let finder = Finder { start_apps: LazyCell::new(Vec::new) };
        assert_eq!(finder.relocate(&path(r"app-1.0.8\x.exe")), Some(path(r"app-1.0.10\x.exe")));
        assert_eq!(finder.relocate(&path(r"app-1.0.9\x.exe")), None, "still there");
        assert_eq!(finder.relocate(&path(r"app-1.0.8\y.exe")), None);
        assert_eq!(finder.relocate(&path(r"gone\app-1.0.8\x.exe")), None);
        place("app-1.0.10.0", "x.exe");
        assert_eq!(finder.relocate(&path(r"app-1.0.8\x.exe")), None, "ambiguous");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn squirrel_targets() {
        assert!(is_squirrel_target(r"shell:AppsFolder\com.squirrel.Discord.Discord"));
        assert!(!is_squirrel_target(r"shell:AppsFolder\MSEdge"));
        assert!(!is_squirrel_target(r"C:\com.squirrel.x.exe"));
    }

    #[test]
    #[ignore = "reads this user's Start menu"]
    fn lists_live_start_apps() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let started = std::time::Instant::now();
        let finder = Finder::new();
        for app in finder.start_apps.iter() {
            eprintln!("{} -> {}", app.id, app.exe);
        }
        eprintln!("listed in {:?}", started.elapsed());
        let local = std::env::var("LOCALAPPDATA").unwrap();
        for old in [r"discord\phoenix-2.0.101321\discord.exe", r"discord\app-1.0.9265\discord.exe", r"githubdesktop\app-3.6.1\githubdesktop.exe"] {
            eprintln!("{old} -> {:?}", finder.relocate(&format!(r"{local}\{old}").to_lowercase()));
        }
    }
}
