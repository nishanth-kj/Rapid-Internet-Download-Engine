//! Display helpers for the download list: sizes, rates, times and file categories.


pub fn bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

/// Size column: "Unknown" until the server reports a length.
pub fn size(total: u64) -> String {
    if total == 0 {
        "Unknown".into()
    } else {
        bytes(total)
    }
}

pub fn rate(bytes_per_sec: f64) -> String {
    if bytes_per_sec <= 0.0 {
        String::new()
    } else {
        format!("{}/s", bytes(bytes_per_sec as u64))
    }
}

pub fn eta(seconds: Option<u64>) -> String {
    match seconds {
        None => String::new(),
        Some(0) => String::new(),
        Some(s) if s >= 86_400 => format!("{}d {:02}h", s / 86_400, (s % 86_400) / 3600),
        Some(s) if s >= 3600 => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
        Some(s) if s >= 60 => format!("{}m {:02}s", s / 60, s % 60),
        Some(s) => format!("{}s", s),
    }
}

/// Folder of a saved file, shortened to its last two parts ("…\Downloads\Video") for narrow
/// columns. (The text shaper breaks lines after "C:", so full paths don't clip cleanly.)
pub fn short_folder(file_path: &str) -> String {
    let parts: Vec<&str> = file_path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    match parts.len() {
        0 | 1 => file_path.to_string(),
        2 => parts[0].to_string(),
        3 => format!("{}\\{}", parts[0], parts[1]),
        n => format!("…\\{}\\{}", parts[n - 3], parts[n - 2]),
    }
}

/// Local date and time, or empty for "never".
pub fn datetime(unix_secs: Option<i64>) -> String {
    use chrono::{Local, TimeZone};
    match unix_secs.and_then(|t| Local.timestamp_opt(t, 0).single()) {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => String::new(),
    }
}

pub use crate::utils::file_category::FileCategory;

/// Icon for a category, in the Segoe MDL2 Assets font (see `ui::view::icon`).
pub trait CategoryGlyph {
    fn glyph(self) -> &'static str;
}

impl CategoryGlyph for FileCategory {
    fn glyph(self) -> &'static str {
        match self {
            FileCategory::Compressed => "\u{E7B8}",
            FileCategory::Documents => "\u{E8A5}",
            FileCategory::Music => "\u{E8D6}",
            FileCategory::Programs => "\u{ECAA}",
            FileCategory::Video => "\u{E714}",
            FileCategory::Images => "\u{EB9F}",
            FileCategory::Other => "\u{E7C3}",
        }
    }
}

/// True for links the engine accepts: http(s) URLs with a host, or magnet links.
pub fn is_supported_link(s: &str) -> bool {
    let s = s.trim();
    if s.starts_with("magnet:?") {
        return true;
    }
    // A .torrent file on this computer.
    if s.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(s).is_file() {
        return true;
    }
    match url::Url::parse(s) {
        Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()),
        Err(_) => false,
    }
}

/// Pulls every supported link out of free text.
pub fn extract_links(text: &str) -> Vec<String> {
    crate::utils::find_links(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_from_extension() {
        assert_eq!(FileCategory::from_filename("a.ZIP"), FileCategory::Compressed);
        assert_eq!(FileCategory::from_filename("movie.mkv"), FileCategory::Video);
        assert_eq!(FileCategory::from_filename("setup.exe"), FileCategory::Programs);
        assert_eq!(FileCategory::from_filename("noext"), FileCategory::Other);
    }

    #[test]
    fn link_extraction() {
        let t = "see https://a.com/x.zip and \"https://a.com/x.zip\"\nftp://no magnet:?xt=urn:btih:abc notaurl";
        assert_eq!(extract_links(t), vec!["https://a.com/x.zip", "magnet:?xt=urn:btih:abc"]);
        assert!(!is_supported_link("https://"));
    }

    #[test]
    fn eta_format() {
        assert_eq!(eta(Some(59)), "59s");
        assert_eq!(eta(Some(61)), "1m 01s");
        assert_eq!(eta(Some(3700)), "1h 01m");
        assert_eq!(eta(None), "");
    }
}

/// Expands one numbered range in a link, IDM style: "file[1-3].zip" -> file1, file2,
/// file3; "img[08-10].jpg" keeps the zero padding; "part[a-c].rar" uses letters.
/// Links without a range come back unchanged. At most 10 000 links.
pub fn expand_pattern(link: &str) -> Vec<String> {
    let (Some(open), Some(close)) = (link.find('['), link.find(']')) else { return vec![link.to_string()] };
    if close < open {
        return vec![link.to_string()];
    }
    let inner = &link[open + 1..close];
    let Some((a, b)) = inner.split_once('-') else { return vec![link.to_string()] };
    let (head, tail) = (&link[..open], &link[close + 1..]);
    if let (Ok(x), Ok(y)) = (a.parse::<u64>(), b.parse::<u64>()) {
        let width = if a.len() > 1 && a.starts_with('0') { a.len() } else { 0 };
        let (lo, hi) = (x.min(y), x.max(y));
        return (lo..=hi).take(10_000).map(|n| format!("{}{:0w$}{}", head, n, tail, w = width)).collect();
    }
    let (ca, cb) = (a.chars().next(), b.chars().next());
    if let (Some(x), Some(y), 1, 1) = (ca, cb, a.chars().count(), b.chars().count()) {
        if x.is_ascii_alphabetic() && y.is_ascii_alphabetic() && x.is_ascii_lowercase() == y.is_ascii_lowercase() {
            let (lo, hi) = (x.min(y), x.max(y));
            return (lo..=hi).map(|c| format!("{}{}{}", head, c, tail)).collect();
        }
    }
    vec![link.to_string()]
}

#[cfg(test)]
mod pattern_tests {
    use super::expand_pattern;

    #[test]
    fn expands_ranges() {
        assert_eq!(expand_pattern("https://x/f[1-3].zip"), vec!["https://x/f1.zip", "https://x/f2.zip", "https://x/f3.zip"]);
        assert_eq!(expand_pattern("https://x/i[08-10].jpg"), vec!["https://x/i08.jpg", "https://x/i09.jpg", "https://x/i10.jpg"]);
        assert_eq!(expand_pattern("https://x/p[a-c].rar").len(), 3);
        assert_eq!(expand_pattern("https://x/plain.zip"), vec!["https://x/plain.zip"]);
        assert_eq!(expand_pattern("https://x/[x-1].zip"), vec!["https://x/[x-1].zip"]);
    }
}

/// Archive passwords written next to links: "Password: x", "pw = x", "Passwort: x".
pub fn find_passwords(text: &str) -> Vec<String> {
    let re = regex::Regex::new(r"(?im)^\s*(?:password|passwort|passwd|pass|pw|pwd|kennwort)\s*[:=]\s*(\S+)").expect("valid");
    let mut out: Vec<String> = Vec::new();
    for c in re.captures_iter(text) {
        let p = c[1].trim_matches(|ch: char| ch == '"' || ch == '\'').to_string();
        if !p.is_empty() && !p.starts_with("http") && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod password_tests {
    use super::find_passwords;

    #[test]
    fn finds_passwords_in_pasted_text() {
        let t = "https://x.example/a.part1.rar\nPassword: s3cret\n pw = \"two\"\nhttps://x.example/b.rar\npassword: s3cret";
        assert_eq!(find_passwords(t), vec!["s3cret", "two"]);
        assert!(find_passwords("no password here").is_empty());
    }
}

/// Batch download file name: prefix + [number] + [original name] + suffix + extension.
/// None keeps the name from the server / address.
pub fn batch_name(link: &str, n: usize, width: usize, prefix: &str, suffix: &str, numbered: bool, keep_name: bool) -> Option<String> {
    if prefix.trim().is_empty() && suffix.trim().is_empty() && !numbered && keep_name {
        return None;
    }
    let original = crate::services::NetworkServiceImpl::extract_filename_from_url(link);
    let (stem, ext) = match original.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 5 => (s.to_string(), format!(".{}", e)),
        _ => (original.clone(), String::new()),
    };
    let mut name = prefix.to_string();
    if numbered {
        name.push_str(&format!("{:0w$}", n, w = width));
    }
    if keep_name || !numbered {
        if numbered {
            name.push('_');
        }
        name.push_str(&stem);
    }
    name.push_str(suffix);
    name.push_str(&ext);
    let clean: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    Some(clean)
}

#[cfg(test)]
mod batch_name_tests {
    use super::batch_name;

    #[test]
    fn names_batch_files() {
        assert_eq!(batch_name("https://x/a/photo.jpg", 3, 3, "", "", false, true), None);
        assert_eq!(batch_name("https://x/a/photo.jpg", 3, 3, "trip_", "_hd", false, true).as_deref(), Some("trip_photo_hd.jpg"));
        assert_eq!(batch_name("https://x/a/photo.jpg", 3, 3, "img", "", true, false).as_deref(), Some("img003.jpg"));
        assert_eq!(batch_name("https://x/a/photo.jpg", 12, 2, "", "-v2", true, true).as_deref(), Some("12_photo-v2.jpg"));
    }
}
