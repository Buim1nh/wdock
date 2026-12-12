//! Files for the launcher: recent items and the user's own folders (Desktop,
//! Documents, Downloads, Pictures, Videos, Music), listed by a worker thread
//! when the launcher opens and dropped when it closes. No Windows Search
//! service, no watcher, nothing running while the launcher is closed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Recent,
    FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::GUID;

use crate::model::search::{self, Candidate, Target};

/// Entries listed at most, so a huge Downloads folder cannot cost memory or time.
const MAX_ENTRIES: usize = 8000;
/// Folder levels below each root.
const MAX_DEPTH: usize = 3;
/// A listing younger than this is reused when the launcher opens again.
const FRESH_FOR: Duration = Duration::from_secs(60);
/// Below a substring match a file name is noise next to apps.
const MIN_SCORE: i32 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Shown name: the file name, without ".lnk" for recent items.
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub recent: bool,
}

struct Listing {
    entries: Vec<FileEntry>,
    at: Option<Instant>,
    running: bool,
}

static LISTING: Mutex<Listing> = Mutex::new(Listing { entries: Vec::new(), at: None, running: false });

/// Lists files in the background unless a recent listing exists; `done` runs
/// on the worker once there is something new to search.
pub fn refresh(done: impl FnOnce() + Send + 'static) {
    {
        let Ok(mut listing) = LISTING.lock() else { return };
        let fresh = listing.at.is_some_and(|at| at.elapsed() < FRESH_FOR) && !listing.entries.is_empty();
        if fresh || listing.running {
            return;
        }
        listing.running = true;
    }
    let spawned = thread::Builder::new().name("file-index".into()).spawn(move || {
        let started = Instant::now();
        let entries = list();
        log::debug!("listed {} files for the launcher in {:?}", entries.len(), started.elapsed());
        if let Ok(mut listing) = LISTING.lock() {
            listing.entries = entries;
            listing.at = Some(Instant::now());
            listing.running = false;
        }
        done();
    });
    if let Err(err) = spawned {
        log::error!("file index thread: {err}");
        if let Ok(mut listing) = LISTING.lock() {
            listing.running = false;
        }
    }
}

/// Frees the listing; the launcher closed.
pub fn release() {
    if let Ok(mut listing) = LISTING.lock()
        && !listing.running {
            listing.entries = Vec::new();
        }
}

/// Best file matches for `query`.
pub fn find(query: &str, limit: usize) -> Vec<Candidate> {
    if limit == 0 || query.trim().chars().count() < 2 {
        return Vec::new();
    }
    let Ok(listing) = LISTING.lock() else { return Vec::new() };
    rank(query, &listing.entries, limit)
        .into_iter()
        .map(|e| Candidate { name: e.name.clone(), target: Target::File(e.path.clone(), e.folder) })
        .collect()
}

fn rank<'a>(query: &str, entries: &'a [FileEntry], limit: usize) -> Vec<&'a FileEntry> {
    let query = query.trim().to_lowercase();
    let mut scored: Vec<(i32, &FileEntry)> = entries
        .iter()
        .filter_map(|e| {
            let name = e.name.to_lowercase();
            let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let score = search::score(&query, &name).max(search::score(&query, &stem))?;
            (score >= MIN_SCORE).then_some((score + if e.recent { 150 } else { 0 }, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    let mut seen: Vec<&str> = Vec::new();
    scored
        .into_iter()
        .filter(|(_, e)| {
            // A recent item and the file it points to have the same name.
            let key = e.name.as_str();
            if seen.contains(&key) { false } else { seen.push(key); true }
        })
        .take(limit)
        .map(|(_, e)| e)
        .collect()
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

fn list() -> Vec<FileEntry> {
    let mut out = Vec::new();
    if let Some(recent) = known_folder(&FOLDERID_Recent) {
        list_recent(&recent, &mut out);
    }
    for id in [&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Videos, &FOLDERID_Music] {
        if let Some(root) = known_folder(id) {
            walk(&root, 0, &mut out);
        }
    }
    out
}

fn list_recent(dir: &Path, out: &mut Vec<FileEntry>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    let mut items: Vec<(std::time::SystemTime, FileEntry)> = read
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let name = file_name.strip_suffix(".lnk")?.to_owned();
            let modified = entry.metadata().and_then(|m| m.modified()).ok()?;
            let path = entry.path().to_string_lossy().into_owned();
            Some((modified, FileEntry { name, path, folder: false, recent: true }))
        })
        .collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.0));
    out.extend(items.into_iter().take(200).map(|(_, e)| e));
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<FileEntry>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    let mut folders = Vec::new();
    for entry in read.flatten() {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if skipped(&name) {
            continue;
        }
        // file_type does not follow links: junctions (OneDrive placeholders,
        // "My Music" in old profiles) are neither walked nor listed twice.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        let folder = kind.is_dir();
        out.push(FileEntry { name, path: path.to_string_lossy().into_owned(), folder, recent: false });
        if folder && depth + 1 < MAX_DEPTH {
            folders.push(path);
        }
    }
    for folder in folders {
        walk(&folder, depth + 1, out);
    }
}

/// Hidden-by-convention, build output and package folders, shell clutter.
fn skipped(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.starts_with('.') || name.starts_with('~') || name.starts_with('$')
        || matches!(lower.as_str(), "desktop.ini" | "thumbs.db" | "node_modules" | "target" | "__pycache__" | "venv" | "bin" | "obj")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, recent: bool) -> FileEntry {
        FileEntry { name: name.into(), path: format!(r"C:\Users\me\{name}"), folder: false, recent }
    }

    #[test]
    fn matches_by_name_or_stem_and_recent_wins() {
        let entries = vec![file("report-2025.docx", false), file("budget.xlsx", false), file("Report final.pdf", true)];
        let names: Vec<_> = rank("report", &entries, 5).iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["Report final.pdf", "report-2025.docx"]);
        assert_eq!(rank("budget", &entries, 5)[0].name, "budget.xlsx");
        assert!(rank("bdgt", &entries, 5).is_empty(), "loose subsequences are noise");
    }

    #[test]
    fn same_name_listed_once() {
        let entries = vec![file("notes.txt", true), file("notes.txt", false)];
        assert_eq!(rank("notes", &entries, 5).len(), 1);
    }

    #[test]
    fn clutter_is_skipped() {
        for name in [".git", "node_modules", "desktop.ini", "~$draft.docx", "Target"] {
            assert!(skipped(name), "{name}");
        }
        assert!(!skipped("Photos"));
    }
}
