//! Pinned dock items changed from the dock itself, one target per line in
//! `%LOCALAPPDATA%\wdock\pinned.txt`. When present it overrides the config's
//! list, so the user's comments in config.toml are never rewritten.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::platform::app_versions;

/// Saved pins that could not be shown this run (an app being updated, a
/// drive that is not connected).
static SKIPPED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn path() -> PathBuf {
    crate::paths::local_dir().join("pinned.txt")
}

pub fn load() -> Option<Vec<String>> {
    let text = fs::read_to_string(path()).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

pub fn save(targets: &[String]) {
    if cfg!(test) {
        return;
    }
    // The dock only knows the pins it shows; the others stay in the file.
    let skipped = SKIPPED.lock().map(|s| s.clone()).unwrap_or_default();
    let targets = with_skipped(targets, &load().unwrap_or_default(), &skipped);
    if let Err(err) = write(&targets) {
        log::warn!("could not save pinned items to {}: {err}", path().display());
    }
}

pub fn keep_skipped(target: &str) {
    if let Ok(mut skipped) = SKIPPED.lock()
        && !skipped.iter().any(|t| t == target) {
            skipped.push(target.to_owned());
        }
}

/// `shown` plus the skipped lines of `saved`, each after the line it followed.
fn with_skipped(shown: &[String], saved: &[String], skipped: &[String]) -> Vec<String> {
    let mut result = shown.to_vec();
    for (i, line) in saved.iter().enumerate() {
        if skipped.contains(line) && !result.contains(line) {
            let at = saved[..i].iter().rev().find_map(|before| result.iter().position(|t| t == before)).map_or(0, |p| p + 1);
            result.insert(at, line.clone());
        }
    }
    result
}

/// Replaces every pin that `find` has a new target for. One that turns out to
/// be on the dock already is dropped, or the app would get two icons.
/// `None` when nothing changed.
fn relocated(targets: &[String], find: impl Fn(&str) -> Option<String>) -> Option<Vec<String>> {
    let found: Vec<Option<String>> = targets.iter().map(|t| find(t)).collect();
    if found.iter().all(Option::is_none) {
        return None;
    }
    let same = |a: &str, b: &str| app_versions::same_app(&a.to_lowercase(), &b.to_lowercase(), None);
    let mut result: Vec<String> = Vec::with_capacity(targets.len());
    for (i, old) in targets.iter().enumerate() {
        let Some(new) = &found[i] else {
            result.push(old.clone());
            continue;
        };
        let live = targets.iter().zip(&found).any(|(t, f)| f.is_none() && same(t, new));
        if live || result.iter().any(|t| same(t, new)) {
            log::info!("dropped the pin {old}: {new} is pinned too");
        } else {
            log::info!("pinned app moved: {old} is now {new}");
            result.push(new.clone());
        }
    }
    Some(result)
}

/// Follows apps that updated themselves into a new version folder.
fn follow_updates(targets: Vec<String>) -> (Vec<String>, bool) {
    let finder = app_versions::Finder::new();
    match relocated(&targets, |t| finder.relocate(t)) {
        Some(targets) => (targets, true),
        None => (targets, false),
    }
}

fn write(targets: &[String]) -> std::io::Result<()> {
    let path = path();
    let mut text = targets.join("\n");
    text.push('\n');
    path.parent().map_or(Ok(()), fs::create_dir_all)?;
    // Renamed into place, so a crash cannot leave half a list.
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &path)
}

/// Copy taskbar shortcuts so unpinning in Explorer does not break wdock pins.
fn own_shortcuts(targets: Vec<String>) -> std::io::Result<Vec<String>> {
    let dir = crate::paths::local_dir().join("imported-taskbar");
    let mut result = Vec::with_capacity(targets.len());
    for (index, target) in targets.into_iter().enumerate() {
        if target.to_lowercase().ends_with(".lnk") {
            let name = std::path::Path::new(&target).file_name()
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "shortcut has no filename"))?;
            let entry_dir = dir.join(format!("{index:04}"));
            fs::create_dir_all(&entry_dir)?;
            let copy = entry_dir.join(name);
            fs::copy(&target, &copy)?;
            result.push(copy.to_string_lossy().into_owned());
        } else {
            result.push(target);
        }
    }
    Ok(result)
}

/// Import only when no wdock list exists. Failed imports are retried next run.
pub fn load_or_import(fallback: &[String]) -> Vec<String> {
    if let Some(saved) = load() {
        let (pins, changed) = follow_updates(saved);
        if changed && let Err(err) = write(&pins) {
            log::warn!("could not save the pins that moved: {err}");
        }
        return pins;
    }
    // The config's list is the user's text: followed in memory, never rewritten.
    let fallback = || follow_updates(fallback.to_vec()).0;
    if path().exists() {
        log::warn!("cannot read saved dock pins; keeping the file unchanged");
        return fallback();
    }
    match crate::platform::taskbar_pins::read() {
        Ok(pins) => {
            let pins = match own_shortcuts(pins) {
                Ok(pins) => pins,
                Err(err) => {
                    log::warn!("could not copy Windows taskbar shortcuts: {err}; retrying on next start");
                    return fallback();
                }
            };
            if let Err(err) = write(&pins) {
                log::warn!("could not save imported taskbar pins: {err}");
            } else {
                log::info!("imported {} taskbar pins", pins.len());
            }
            pins
        }
        Err(err) => {
            log::warn!("could not import Windows taskbar pins: {err}; retrying on next start");
            fallback()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{relocated, with_skipped};

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| (*i).to_owned()).collect()
    }

    #[test]
    fn moved_pin_keeps_the_others_and_the_order() {
        let pins = list(&["# mine", "shell:AppsFolder\\MSEdge", r"c:\x\app-1.0\x.exe", r"c:\gone.exe", r"c:\y.lnk"]);
        let find = |t: &str| t.ends_with("x.exe").then(|| r"c:\x\app-2.0\x.exe".to_owned());
        let expected = list(&["# mine", "shell:AppsFolder\\MSEdge", r"c:\x\app-2.0\x.exe", r"c:\gone.exe", r"c:\y.lnk"]);
        assert_eq!(relocated(&pins, find), Some(expected));
        assert_eq!(relocated(&pins, |_| None), None);
    }

    #[test]
    fn moved_pin_that_is_already_pinned_is_dropped() {
        let new = r"shell:AppsFolder\com.squirrel.X.X";
        let find = |t: &str| t.contains("app-").then(|| new.to_owned());
        assert_eq!(relocated(&list(&[r"c:\x\app-1.0\x.exe", "a", new]), find), Some(list(&["a", new])));
        assert_eq!(relocated(&list(&[r"c:\x\app-1.0\x.exe", "a", r"c:\x\app-1.1\x.exe"]), find), Some(list(&[new, "a"])));
    }

    #[test]
    fn skipped_pins_stay_in_the_file() {
        let saved = list(&["dead1", "a", "b", "dead2", "dead3", "c"]);
        let skipped = list(&["dead1", "dead2", "dead3", "never saved"]);
        assert_eq!(with_skipped(&list(&["a", "b", "c", "new"]), &saved, &skipped), list(&["dead1", "a", "b", "dead2", "dead3", "c", "new"]));
        // "b" was unpinned: its neighbours fall back to the line before it.
        assert_eq!(with_skipped(&list(&["c", "a"]), &saved, &skipped), list(&["dead1", "c", "a", "dead2", "dead3"]));
    }

    #[test]
    #[ignore = "imports current Windows taskbar into this user's wdock data"]
    fn imports_live_taskbar_once() {
        use windows::Win32::System::Com::{CoInitializeEx, CoCreateInstance, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
        use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap(); }
        assert!(super::load().is_none(), "existing wdock pins must not be overwritten");
        let expected = crate::platform::taskbar_pins::read().unwrap();
        assert!(!expected.is_empty());
        let actual = super::load_or_import(&[]);
        assert_eq!(actual.len(), expected.len());
        assert_eq!(super::load().unwrap(), actual);
        let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap() };
        for (original, copied) in expected.iter().zip(&actual) {
            let old = crate::model::apps::Pinned::resolve(&wic, original, 32).unwrap();
            let new = crate::model::apps::Pinned::resolve(&wic, copied, 32).unwrap();
            assert_eq!(old.name, new.name);
            assert_eq!(old.aumid, new.aumid);
            assert_eq!(old.exe, new.exe);
            assert!(new.icon.is_some());
        }
        eprintln!("Imported {} taskbar pins in order", actual.len());
    }
}
