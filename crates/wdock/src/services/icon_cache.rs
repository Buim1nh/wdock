//! Disk cache for the names and icons of pinned and running apps, in
//! `%LOCALAPPDATA%\wdock\icons`. Asking the shell for an icon loads its
//! namespace DLLs into the process (several MB that stay) and can take
//! hundreds of milliseconds on the UI thread; a cached entry is a file read
//! and a WIC bitmap. Entries are checked against the program they describe
//! (its time and size), so an updated app gets its new icon.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Graphics::Imaging::{GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory};
use windows::core::Interface;

const MAGIC: &[u8; 4] = b"WDI1";
/// Largest icon worth keeping (512 px).
const MAX_SIDE: u32 = 512;
/// An entry with nothing on disk to check it against is trusted this long.
const UNCHECKED_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
const NONE: u32 = u32::MAX;

pub struct Entry {
    pub name: String,
    pub aumid: Option<String>,
    pub exe: Option<String>,
    /// What the dock runs for an app that is not pinned.
    pub launch: Option<String>,
    pub icon: Option<IWICBitmapSource>,
}

fn dir() -> PathBuf {
    crate::paths::local_dir().join("icons")
}

/// FNV-1a: stable across runs and versions, unlike `DefaultHasher`.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn file(kind: &str, key: &str, size: u32) -> PathBuf {
    dir().join(format!("{kind}-{:016x}-{size}.bin", hash(&key.to_lowercase())))
}

/// Modification time and length of a file, 0 when it cannot be read.
fn stamp(path: &str) -> u64 {
    let Ok(meta) = fs::metadata(path) else { return 0 };
    let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
    time ^ meta.len().rotate_left(32)
}

fn is_file_path(text: &str) -> bool {
    let b = text.as_bytes();
    (b.len() > 2 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || text.starts_with(r"\\")
}

/// The file whose change invalidates the entry: the program it runs (an
/// update replaces it), else the target itself when that is a path.
fn validator(key: &str, exe: Option<&str>) -> Option<String> {
    exe.filter(|e| is_file_path(e)).or(Some(key).filter(|k| is_file_path(k))).map(str::to_owned)
}

pub fn get(wic: &IWICImagingFactory, kind: &str, key: &str, size: u32) -> Option<Entry> {
    let path = file(kind, key, size);
    let data = fs::read(&path).ok()?;
    let parsed = parse(&data);
    let Some((stored, name, aumid, exe, launch, pixels)) = parsed else {
        let _ = fs::remove_file(&path);
        return None;
    };
    let valid = match validator(key, exe.as_deref()) {
        Some(file) => stored == stamp(&file),
        None => fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age < UNCHECKED_TTL),
    };
    if !valid {
        return None;
    }
    let icon = match pixels {
        Some((width, height, bytes)) => Some(bitmap(wic, width, height, &bytes)?),
        None => None,
    };
    Some(Entry { name, aumid, exe, launch, icon })
}

pub fn put(kind: &str, key: &str, size: u32, entry: &Entry) {
    let pixels = entry.icon.as_ref().and_then(read_pixels);
    let stored = validator(key, entry.exe.as_deref()).map_or(0, |f| stamp(&f));
    let mut out = Vec::with_capacity(64 + pixels.as_ref().map_or(0, |p| p.2.len()));
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&stored.to_le_bytes());
    put_str(&mut out, Some(&entry.name));
    put_str(&mut out, entry.aumid.as_deref());
    put_str(&mut out, entry.exe.as_deref());
    put_str(&mut out, entry.launch.as_deref());
    match &pixels {
        Some((width, height, bytes)) => {
            out.extend_from_slice(&width.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.extend_from_slice(bytes);
        }
        None => out.extend_from_slice(&NONE.to_le_bytes()),
    }
    if let Err(err) = write(&file(kind, key, size), &out) {
        log::debug!("icon cache write for {key}: {err}");
    }
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir())?;
    let tmp = path.with_extension("tmp");
    fs::File::create(&tmp)?.write_all(bytes)?;
    fs::rename(&tmp, path)
}

fn put_str(out: &mut Vec<u8>, text: Option<&str>) {
    match text {
        Some(text) => {
            out.extend_from_slice(&(text.len() as u32).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        None => out.extend_from_slice(&NONE.to_le_bytes()),
    }
}

type Parsed = (u64, String, Option<String>, Option<String>, Option<String>, Option<(u32, u32, Vec<u8>)>);

fn parse(mut data: &[u8]) -> Option<Parsed> {
    fn u32_(r: &mut &[u8]) -> Option<u32> {
        let mut b = [0; 4];
        r.read_exact(&mut b).ok()?;
        Some(u32::from_le_bytes(b))
    }
    fn str_(r: &mut &[u8]) -> Option<Option<String>> {
        let len = u32_(r)?;
        if len == NONE {
            return Some(None);
        }
        let len = len as usize;
        if len > r.len() {
            return None;
        }
        let (text, rest) = r.split_at(len);
        *r = rest;
        Some(Some(String::from_utf8(text.to_vec()).ok()?))
    }
    let r = &mut data;
    let mut magic = [0; 4];
    r.read_exact(&mut magic).ok()?;
    if &magic != MAGIC {
        return None;
    }
    let mut stamp = [0; 8];
    r.read_exact(&mut stamp).ok()?;
    let name = str_(r)??;
    let aumid = str_(r)?;
    let exe = str_(r)?;
    let launch = str_(r)?;
    let width = u32_(r)?;
    let pixels = if width == NONE {
        None
    } else {
        let height = u32_(r)?;
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || r.len() != (width * height * 4) as usize {
            return None;
        }
        Some((width, height, r.to_vec()))
    };
    Some((u64::from_le_bytes(stamp), name, aumid, exe, launch, pixels))
}

pub fn read_pixels(image: &IWICBitmapSource) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let (mut width, mut height) = (0, 0);
        image.GetSize(&mut width, &mut height).ok()?;
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return None;
        }
        if image.GetPixelFormat().ok()? != GUID_WICPixelFormat32bppPBGRA {
            return None;
        }
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        image.CopyPixels(std::ptr::null(), width * 4, &mut pixels).ok()?;
        Some((width, height, pixels))
    }
}

pub fn bitmap(wic: &IWICImagingFactory, width: u32, height: u32, pixels: &[u8]) -> Option<IWICBitmapSource> {
    unsafe {
        wic.CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat32bppPBGRA, width * 4, pixels)
            .ok()?
            .cast()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_round_trip() {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&7u64.to_le_bytes());
        put_str(&mut out, Some("Edge"));
        put_str(&mut out, Some("msedge"));
        put_str(&mut out, None);
        put_str(&mut out, Some("shell:AppsFolder\\MSEdge"));
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let (stamp, name, aumid, exe, launch, pixels) = parse(&out).unwrap();
        assert_eq!((stamp, name.as_str(), aumid.as_deref(), exe), (7, "Edge", Some("msedge"), None));
        assert_eq!(launch.as_deref(), Some(r"shell:AppsFolder\MSEdge"));
        assert_eq!(pixels, Some((2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8])));
        // Truncated pixels are refused.
        assert!(parse(&out[..out.len() - 1]).is_none());
        assert!(parse(b"nope").is_none());
    }

    #[test]
    fn validators() {
        assert_eq!(validator(r"C:\Apps\a.exe", None).as_deref(), Some(r"C:\Apps\a.exe"));
        assert_eq!(validator(r"C:\Links\a.lnk", Some(r"c:\apps\a.exe")).as_deref(), Some(r"c:\apps\a.exe"));
        assert_eq!(validator(r"shell:AppsFolder\MSEdge", Some(r"c:\edge\msedge.exe")).as_deref(), Some(r"c:\edge\msedge.exe"));
        assert_eq!(validator(r"shell:AppsFolder\X", None), None);
        assert_eq!(validator(r"shell:AppsFolder\X", Some("hwnd:1f")), None);
    }
}
