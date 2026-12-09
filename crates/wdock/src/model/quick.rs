//! Launcher shortcuts that need no index: a typed URL or path to open
//! directly, a "> command" to run like Win+R, and a web search fallback.

/// Typed text that is itself something to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Direct {
    Url(String),
    Path(String),
}

const SCHEMES: &[&str] = &["http://", "https://", "ftp://", "mailto:", "file:", "ms-settings:", "shell:"];

/// Common top-level domains, so "notepad.exe" or "v1.2" are not taken for sites.
const TLDS: &[&str] = &[
    "com", "net", "org", "io", "dev", "app", "ai", "co", "me", "info", "biz", "xyz", "edu", "gov", "tv", "gg", "so",
    "to", "ly", "sh", "us", "uk", "de", "fr", "jp", "kr", "cn", "ru", "vn", "au", "ca", "in", "eu", "nl", "it", "es",
    "page", "site", "tech", "blog", "cloud", "online", "store", "news", "wiki",
];

/// Recognizes URLs ("github.com", "https://x.y", "localhost:3000") and paths
/// ("C:\Users", "~/Downloads", "%APPDATA%", "\\server\share").
pub fn direct(query: &str, env: impl Fn(&str) -> Option<String>) -> Option<Direct> {
    let q = query.trim();
    if q.is_empty() || q.starts_with('>') {
        return None;
    }
    let lower = q.to_lowercase();
    if SCHEMES.iter().any(|s| lower.starts_with(s)) && !q.contains(' ') {
        return Some(Direct::Url(q.to_owned()));
    }
    if q.contains(char::is_whitespace) && !looks_like_path(q) {
        return None;
    }
    if looks_like_path(q) {
        return expand(q, &env).map(Direct::Path);
    }
    if lower.starts_with("localhost") && (lower.len() == 9 || lower[9..].starts_with([':', '/'])) {
        return Some(Direct::Url(format!("http://{q}")));
    }
    let host = lower.split(['/', '?', '#']).next()?;
    let host = host.split(':').next()?;
    if is_ipv4(host) && lower.contains([':', '/']) {
        return Some(Direct::Url(format!("http://{q}")));
    }
    let labels: Vec<&str> = host.split('.').collect();
    let tld = *labels.last()?;
    let valid = labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && TLDS.contains(&tld);
    valid.then(|| Direct::Url(format!("https://{q}")))
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok())
}

fn looks_like_path(q: &str) -> bool {
    let b = q.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/'))
        || q.starts_with("\\\\")
        || q == "~"
        || q.starts_with("~\\")
        || q.starts_with("~/")
        || (q.starts_with('%') && q[1..].contains('%'))
}

/// Expands "~" and "%VAR%"; `None` if a variable is unknown.
fn expand(path: &str, env: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let rest = if let Some(rest) = path.strip_prefix('~') {
        out.push_str(&env("USERPROFILE")?);
        rest
    } else {
        path
    };
    let mut parts = rest.split('%');
    out.push_str(parts.next().unwrap_or_default());
    let mut inside = true;
    for part in parts {
        if inside {
            out.push_str(&env(part)?);
        } else {
            out.push_str(part);
        }
        inside = !inside;
    }
    // An odd number of '%' leaves `inside` false here: the last one was unmatched.
    if !inside {
        return None;
    }
    let out = out.replace('/', "\\");
    // "C:" alone means the current directory on that drive; open its root.
    Some(if out.len() == 2 && out.ends_with(':') { format!("{out}\\") } else { out })
}

/// "> program args": the program and its parameters, Win+R style.
pub fn command(query: &str) -> Option<(String, String)> {
    let line = query.trim_start().strip_prefix('>')?.trim();
    if line.is_empty() {
        return None;
    }
    if let Some(rest) = line.strip_prefix('"') {
        let (program, args) = rest.split_once('"')?;
        return Some((program.to_owned(), args.trim().to_owned()));
    }
    let (program, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    Some((program.to_owned(), args.trim().to_owned()))
}

/// Google search URL for `query`, percent-encoded.
pub fn web_search(query: &str) -> String {
    let mut url = String::from("https://www.google.com/search?q=");
    for byte in query.trim().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => url.push(byte as char),
            b' ' => url.push('+'),
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(name: &str) -> Option<String> {
        match name {
            "USERPROFILE" => Some(r"C:\Users\me".into()),
            "APPDATA" => Some(r"C:\Users\me\AppData\Roaming".into()),
            _ => None,
        }
    }

    fn url(s: &str) -> Option<Direct> {
        Some(Direct::Url(s.into()))
    }

    fn path(s: &str) -> Option<Direct> {
        Some(Direct::Path(s.into()))
    }

    #[test]
    fn urls() {
        assert_eq!(direct("github.com", env), url("https://github.com"));
        assert_eq!(direct("github.com/Buim1nh/wdock", env), url("https://github.com/Buim1nh/wdock"));
        assert_eq!(direct("https://example.org/a b", env), None);
        assert_eq!(direct("http://x.y", env), url("http://x.y"));
        assert_eq!(direct("localhost:3000", env), url("http://localhost:3000"));
        assert_eq!(direct("192.168.1.1/admin", env), url("http://192.168.1.1/admin"));
        assert_eq!(direct("vnexpress.net", env), url("https://vnexpress.net"));
        assert_eq!(direct("ms-settings:display", env), url("ms-settings:display"));
    }

    #[test]
    fn not_urls() {
        for q in ["notepad.exe", "v1.2", "chrome", "visual studio code", "node.js docs", "1.5", "e.g.", "> ping 1.1.1.1"] {
            assert_eq!(direct(q, env), None, "{q:?}");
        }
    }

    #[test]
    fn paths() {
        assert_eq!(direct(r"C:\Windows", env), path(r"C:\Windows"));
        assert_eq!(direct("c:/temp/a b", env), path(r"c:\temp\a b"));
        assert_eq!(direct("D:", env), path(r"D:\"));
        assert_eq!(direct("~/Downloads", env), path(r"C:\Users\me\Downloads"));
        assert_eq!(direct("~", env), path(r"C:\Users\me"));
        assert_eq!(direct(r"%APPDATA%\wdock", env), path(r"C:\Users\me\AppData\Roaming\wdock"));
        assert_eq!(direct(r"\\nas\share", env), path(r"\\nas\share"));
        assert_eq!(direct("%NOPE%", env), None);
        assert_eq!(direct("%APPDATA", env), None);
    }

    #[test]
    fn commands() {
        assert_eq!(command("> ping 1.1.1.1 -t"), Some(("ping".into(), "1.1.1.1 -t".into())));
        assert_eq!(command(">cmd"), Some(("cmd".into(), "".into())));
        assert_eq!(command(r#"> "C:\Program Files\x.exe" --flag"#), Some((r"C:\Program Files\x.exe".into(), "--flag".into())));
        assert_eq!(command(">   "), None);
        assert_eq!(command("ping"), None);
    }

    #[test]
    fn web_search_is_encoded() {
        assert_eq!(web_search(" rust & c++ "), "https://www.google.com/search?q=rust+%26+c%2B%2B");
        assert_eq!(web_search("phở"), "https://www.google.com/search?q=ph%E1%BB%9F");
    }
}
