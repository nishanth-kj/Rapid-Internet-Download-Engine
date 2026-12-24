//! Finds links: in pasted text of any kind, and in a web page's HTML.

use crate::utils::file_category::FileCategory;
use regex::Regex;
use std::sync::LazyLock;
use url::Url;

/// What a web page offers for download.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PageLinks {
    pub title: String,
    /// Addresses that name a file, a stream playlist, or are magnets.
    pub files: Vec<String>,
    /// Links that look like downloads but don't name a file ("/download?id=5"); ask the server.
    pub maybe: Vec<String>,
    /// Pictures whose address doesn't name a file ("/photo?id=5"); ask the server.
    pub pictures: Vec<String>,
    /// The page has a video or audio player.
    pub player: bool,
    /// Videos on sites with their own player (YouTube, Vimeo, …), embedded or linked.
    pub videos: Vec<String>,
    /// Other pages shown inside this one; players and download boxes often live there.
    pub frames: Vec<String>,
}

/// Files worth listing whose type has no category of its own.
const MORE_TYPES: &[&str] = &[
    "torrent", "m3u8", "mpd", "srt", "vtt", "ass", "ssa", "sub", "nfo", "sfv", "bin", "jar", "mobi", "azw3", "cbz", "cbr", "djvu", "f4v", "ogv", "ogm", "rmvb",
    "vob", "m2ts", "mka", "ape", "mid", "midi", "xapk", "apks", "obb", "ipa", "vsix", "crx", "xpi", "whl", "patch", "zipx", "arj", "lzh", "z", "psd", "ttf", "otf",
    "woff", "woff2", "stl", "step", "dwg", "sql", "db", "sqlite", "json", "xml", "ics", "vcf", "gpx", "kml", "ova", "vhd", "vmdk", "qcow2",
];
/// Page furniture: never worth listing when a page merely loads it.
const FURNITURE: &[&str] = &["ico", "svg", "woff", "woff2", "ttf", "otf", "json", "xml", "vtt"];

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?:https?://|magnet:\?|\bwww\.)[^\s"'<>`{}|^\\]+"#).unwrap());
static BARE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?:^|[\s"'(<>,;])((?:[a-z0-9-]+\.)+[a-z]{2,}(?::\d+)?/[^\s"'<>`{}|^\\]+)"#).unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<([a-z][a-z0-9]*)\b((?:[^>"']|"[^"]*"|'[^']*')*)>"#).unwrap());
static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)([a-z][\w:-]*)\s*(?:=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?"#).unwrap());
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static CSS_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)url\(\s*(?:&quot;|["'])?([^"')&\s]+)"#).unwrap());
static PLAYER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<(?:video|audio)\b|og:(?:video|audio)|class=["'][^"']*\bplayer\b|jwplayer|video-js|plyr|"@type"\s*:\s*"(?:Video|Audio)Object""#).unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static DOWNLOAD_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:^|[/?&=._-])(?:downloads?|dl|getfile|get-file|attachments?|file_?id)(?:$|[/?&=._-])").unwrap());

/// Single videos only: a site's other pages (profiles, search) are not videos.
static VIDEO_PAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^https?://(?:[a-z0-9-]+\.)*(?:
            youtube(?:-nocookie)?\.com/(?:watch\?(?:.*&)?v=|shorts/|live/|embed/)[\w-]{6}
          | youtu\.be/[\w-]{6}
          | vimeo\.com/(?:.*/)?\d{5}
          | dailymotion\.com/(?:embed/)?video/\w
          | twitch\.tv/(?:videos/\d|.+/clip/\w)
          | tiktok\.com/@[^/]+/video/\d
          | streamable\.com/[a-z0-9]{4}
          | rumble\.com/(?:embed/)?v[a-z0-9]{4}
          | bilibili\.com/video/\w
        )",
    )
    .unwrap()
});

pub fn is_single_video(url: &str) -> bool {
    VIDEO_PAGE.is_match(url)
}

fn push(list: &mut Vec<String>, link: String) {
    if !link.is_empty() && !list.contains(&link) {
        list.push(link);
    }
}

/// `&amp;` in HTML, `\/` and `\u0026` in scripts.
fn unescape(text: &str) -> String {
    let mut s = text.replace("\\/", "/");
    for (from, to) in [("\\u002F", "/"), ("\\u002f", "/"), ("\\u0026", "&"), ("\\u003D", "="), ("\\u003d", "="), ("&amp;", "&"), ("&#38;", "&"), ("&#x26;", "&"), ("&quot;", "\""), ("&#34;", "\""), ("&#39;", "'"), ("&#x27;", "'"), ("&apos;", "'")] {
        if s.contains(from) {
            s = s.replace(from, to);
        }
    }
    s
}

/// Drops what belongs to the sentence around a link: "(see https://a.b/c)." -> "https://a.b/c".
fn trim_end(link: &str) -> &str {
    // Forum markup: "[url=https://a.b/c]text[/url]" ends at the "]" that nothing opened.
    let mut open = 0i32;
    let end = link.char_indices().find(|(_, c)| {
        open += (*c == '[') as i32 - (*c == ']') as i32;
        open < 0
    });
    let mut l = &link[..end.map_or(link.len(), |(i, _)| i)];
    loop {
        let Some(last) = l.chars().last() else { return l };
        let unmatched = |open: char, close: char| last == close && l.matches(close).count() > l.matches(open).count();
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '*' | '(' | '[') || unmatched('(', ')') || unmatched('[', ']') {
            l = &l[..l.len() - last.len_utf8()];
        } else {
            return l;
        }
    }
}

/// "https://a/1.ziphttps://b/2.zip" is two links pasted without a space. After '/', '=' and
/// the like, a second address is part of the first ("…/web/2020/https://site.example").
fn split_glued(link: &str) -> Vec<&str> {
    let lower = link.to_ascii_lowercase();
    let mut cuts = vec![0];
    for scheme in ["http://", "https://", "magnet:?"] {
        for (i, _) in lower.match_indices(scheme) {
            if i > 0 && lower.as_bytes()[i - 1].is_ascii_alphanumeric() {
                cuts.push(i);
            }
        }
    }
    cuts.sort_unstable();
    cuts.iter().enumerate().map(|(n, &from)| &link[from..cuts.get(n + 1).copied().unwrap_or(link.len())]).collect()
}

/// The real address behind the "you are leaving" links of Google, YouTube, Facebook and others.
pub fn unwrap_redirect(link: &str) -> String {
    let Ok(u) = Url::parse(link) else { return link.to_string() };
    let host = u.host_str().unwrap_or("").trim_start_matches("www.").to_ascii_lowercase();
    let wrapper = matches!(
        (host.as_str(), u.path()),
        ("google.com", "/url") | ("youtube.com", "/redirect") | ("l.facebook.com" | "lm.facebook.com" | "l.instagram.com", _) | ("out.reddit.com", _) | ("duckduckgo.com", "/l/") | ("steamcommunity.com", "/linkfilter/")
    );
    if !wrapper {
        return link.to_string();
    }
    u.query_pairs().find(|(_, v)| v.starts_with("http://") || v.starts_with("https://")).map(|(_, v)| v.into_owned()).unwrap_or_else(|| link.to_string())
}

/// Every link in pasted text: one per line, inside sentences, HTML, JSON or forum posts, glued
/// together, "hxxp://" and "www." forms, and bare "site.example/file.zip" addresses.
pub fn find_links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // .torrent files on this computer, one per line (paths may contain spaces).
    for line in text.lines().map(|l| l.trim().trim_matches('"')) {
        if line.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(line).is_file() {
            push(&mut out, line.to_string());
        }
    }
    let clean = unescape(text).replace("hxxp://", "http://").replace("hxxps://", "https://").replace("[.]", ".");
    let mut found: Vec<(usize, String)> = Vec::new();
    for m in LINK.find_iter(&clean) {
        // "https://www.site" is found from its start; skip a "www." inside a longer word or path.
        if m.as_str().get(..4).is_some_and(|w| w.eq_ignore_ascii_case("www.")) {
            if clean[..m.start()].ends_with(['/', '.', '@', '-']) {
                continue;
            }
            let l = trim_end(m.as_str());
            if l[4..].contains('.') {
                found.push((m.start(), format!("https://{}", l)));
            }
            continue;
        }
        for part in split_glued(m.as_str()) {
            found.push((m.start(), trim_end(part).to_string()));
        }
    }
    for c in BARE_FILE.captures_iter(&clean) {
        let m = c.get(1).expect("group 1 always matches");
        let l = format!("https://{}", trim_end(m.as_str()));
        if !m.as_str().to_ascii_lowercase().starts_with("www.") && names_a_file(&l) {
            found.push((m.start(), l));
        }
    }
    found.sort_by_key(|(at, _)| *at); // stable: glued links keep their order
    for (_, l) in found {
        let ok = l.starts_with("magnet:?") && l.len() > 8 || Url::parse(&l).is_ok_and(|u| u.host_str().is_some_and(|h| !h.is_empty()));
        if ok {
            push(&mut out, unwrap_redirect(&l));
        }
    }
    out
}

fn extension(url: &str) -> String {
    let Ok(u) = Url::parse(url) else { return String::new() };
    let name = u.path().rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default()
}

/// True when the address ends in a file name of a type worth downloading.
pub fn names_a_file(url: &str) -> bool {
    let ext = extension(url);
    let volume = ext.len() == 3 && (ext.chars().all(|c| c.is_ascii_digit()) || (ext.starts_with(['r', 'z']) && ext[1..].chars().all(|c| c.is_ascii_digit())));
    !ext.is_empty() && (volume || MORE_TYPES.contains(&ext.as_str()) || FileCategory::from_filename(&format!("x.{}", ext)) != FileCategory::Other)
}

/// The largest picture of a `srcset` ("a.jpg 480w, b.jpg 1080w").
fn largest_of_srcset(set: &str) -> Option<&str> {
    set.split(", ")
        .filter_map(|c| {
            let mut p = c.trim().trim_end_matches(',').split_whitespace();
            let url = p.next()?;
            let size = p.next().and_then(|d| d.trim_end_matches(['w', 'x', 'h']).parse::<f64>().ok()).unwrap_or(1.0);
            Some((url, size))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(u, _)| u)
}

/// Everything downloadable on a page: links, players, pictures, embedded videos, magnets, and
/// addresses inside scripts.
pub fn scan_page(html: &str, page_url: &str) -> PageLinks {
    let mut out = PageLinks::default();
    let Ok(page) = Url::parse(page_url) else { return out };
    let html = COMMENT.replace_all(html, "");
    out.title = TITLE.captures(&html).map(|c| unescape(c[1].trim()).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    out.player = PLAYER.is_match(&html);
    let mut base = page.clone();
    let mut maybe = Vec::new();

    for tag in TAG.captures_iter(&html) {
        let name = tag[1].to_ascii_lowercase();
        let attrs: Vec<(String, String)> = ATTR
            .captures_iter(&tag[2])
            .map(|a| (a[1].to_ascii_lowercase(), unescape(a.get(2).or(a.get(3)).or(a.get(4)).map_or("", |m| m.as_str()).trim())))
            .collect();
        let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        let resolve = |v: &str| -> Option<String> {
            if v.starts_with("magnet:?") {
                return Some(v.to_string());
            }
            let mut u = base.join(v).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
            u.set_fragment(None);
            Some(unwrap_redirect(u.as_str()))
        };
        match name.as_str() {
            "base" => {
                if let Some(b) = get("href").and_then(|h| page.join(h).ok()) {
                    base = b;
                }
                continue;
            }
            "iframe" | "frame" => {
                if let Some(u) = get("src").filter(|s| !s.is_empty()).or(get("data-src")).and_then(resolve) {
                    if is_single_video(&u) {
                        push(&mut out.videos, u);
                    } else if names_a_file(&u) {
                        push(&mut out.files, u);
                    } else if u != page.as_str() {
                        push(&mut out.frames, u);
                    }
                }
                continue;
            }
            _ => {}
        }
        for (key, value) in &attrs {
            if value.is_empty() {
                continue;
            }
            if key == "srcset" || key == "data-srcset" {
                if let Some(u) = largest_of_srcset(value).and_then(resolve).filter(|u| names_a_file(u)) {
                    push(&mut out.files, u);
                }
                continue;
            }
            let link_like = matches!(key.as_str(), "href" | "src" | "data" | "poster" | "content" | "value" | "action") || key.starts_with("data-");
            if !link_like {
                continue;
            }
            // Free-form attributes: only complete addresses, or something that names a file.
            let free = !matches!(key.as_str(), "href" | "src" | "poster" | "data");
            if free && (value.contains(char::is_whitespace) || value.starts_with(['{', '[']) || !(value.contains('/') || resolve(value).is_some_and(|u| names_a_file(&u)))) {
                continue; // JSON in attributes is covered by the search over the whole page
            }
            let Some(u) = resolve(value) else { continue };
            if u.starts_with("magnet:?") {
                push(&mut out.files, u);
            } else if is_single_video(&u) {
                push(&mut out.videos, u);
            } else if names_a_file(&u) {
                let loaded_only = name != "a" && FURNITURE.contains(&extension(&u).as_str()) && !(name == "track" && key == "src");
                if !loaded_only {
                    push(&mut out.files, u);
                }
            } else if name == "a" && key == "href" && (get("download").is_some() || DOWNLOAD_WORD.is_match(u.split_once("://").map_or("", |(_, r)| r))) {
                push(&mut maybe, u);
            } else if matches!(name.as_str(), "video" | "audio" | "source" | "embed" | "object") && matches!(key.as_str(), "src" | "data") {
                push(&mut maybe, u);
            } else if matches!((name.as_str(), key.as_str()), ("img", "src" | "data-src" | "data-original" | "data-lazy-src")) {
                push(&mut out.pictures, u);
            }
        }
    }
    // Background pictures in styles.
    for c in CSS_URL.captures_iter(&html) {
        if let Some(u) = base.join(&c[1]).ok().filter(|u| matches!(u.scheme(), "http" | "https") && FileCategory::from_filename(u.path()) == FileCategory::Images) {
            if !FURNITURE.contains(&extension(u.as_str()).as_str()) {
                push(&mut out.files, u.to_string());
            }
        }
    }
    // Players and download buttons often keep their address in a script.
    for l in find_links(&html) {
        if l.starts_with("magnet:?") || (names_a_file(&l) && !FURNITURE.contains(&extension(&l).as_str())) {
            push(&mut out.files, l);
        }
    }
    out.maybe = maybe.into_iter().filter(|m| !out.files.contains(m)).collect();
    out
}
