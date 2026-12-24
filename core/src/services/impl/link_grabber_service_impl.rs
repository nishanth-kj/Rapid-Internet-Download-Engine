use crate::config::{LinkGrabberSettings, PackagizerRule};
use crate::constants::{LinkState, VideoChoice};
use crate::services::{LinkGrabberServiceTrait, NetworkServiceImpl};
use futures::StreamExt;

pub struct LinkGrabberServiceImpl;

/// One link in the Link Grabber after it was checked.
#[derive(Debug, Clone, PartialEq)]
pub struct GrabbedLink {
    pub url: String,
    pub filename: String,
    pub size: Option<u64>,
    pub host: String,
    pub state: LinkState,
    /// Package (group) it belongs to; files of one package share a folder.
    pub package: String,
    /// Folder from a packagizer rule (empty = the package folder under the chosen folder).
    pub folder: String,
    /// Why the link is offline.
    pub error: Option<String>,
    /// The web page it was found on (sent as the Referer; many hosts ask for it).
    pub found_on: Option<String>,
    /// How to save it, for a video that yt-dlp downloads.
    pub video: Option<VideoChoice>,
    /// Best resolution the video has, 0 = unknown.
    pub best_height: u32,
}

impl GrabbedLink {
    fn new(url: String) -> Self {
        let host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| if url.starts_with("magnet:") { "magnet".into() } else { String::new() });
        Self { filename: String::new(), size: None, host, state: LinkState::Unknown, package: String::new(), folder: String::new(), error: None, found_on: None, video: None, best_height: 0, url }
    }

    fn from_video(v: crate::services::VideoEntry) -> Self {
        let title = safe_name(&v.title);
        let mut link = Self {
            package: if v.playlist.is_empty() { title.clone() } else { safe_name(&v.playlist) },
            filename: title,
            state: LinkState::Online,
            best_height: v.best_height,
            ..Self::new(v.url)
        };
        link.filename.push_str(".mp4");
        link.video = Some(VideoChoice::default());
        link
    }

    /// Picks the format and quality of a video; the file name follows.
    pub fn choose(&mut self, choice: VideoChoice) {
        let Some(old) = self.video.replace(choice) else { return self.video = None };
        if let Some(stem) = self.filename.strip_suffix(&format!(".{}", old.format.ext())) {
            self.filename = format!("{}.{}", stem, choice.format.ext());
        }
    }

    pub fn category(&self) -> crate::utils::file_category::FileCategory {
        crate::utils::file_category::FileCategory::from_filename(&self.filename)
    }

    /// Ticked when it first appears: anything that answers, except the pictures a page shows.
    pub fn ticked_at_first(&self) -> bool {
        self.state != LinkState::Offline && !(self.found_on.is_some() && self.category() == crate::utils::file_category::FileCategory::Images)
    }
}

/// What a link turned out to be.
enum Checked {
    Link(GrabbedLink),
    /// A web page, not a file.
    Page,
}

/// Most links listed from one page, and most unnamed "download" links asked per page.
const MAX_PER_PAGE: usize = 1000;
const MAX_MAYBE: usize = 60;

/// A name that is safe as a file or folder name on every OS.
fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).take(120).collect();
    s.trim().trim_end_matches('.').to_string()
}

/// Case-insensitive wildcard match: `*` = any text, `?` = one character.
pub(crate) fn wildcard(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.to_lowercase().chars().collect(), text.to_lowercase().chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

impl LinkGrabberServiceTrait for LinkGrabberServiceImpl {
    fn package_name(&self, filename: &str) -> String {
        let mut name = filename.to_string();
        // Strip up to two extensions (".tar.gz", ".part1.rar").
        for _ in 0..2 {
            if let Some((stem, ext)) = name.rsplit_once('.') {
                if !stem.is_empty() && ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                    name = stem.to_string();
                }
            }
        }
        // Part markers: "name.part01", "name.001", "name-cd1", "name_part2", "name (1)".
        let lower = name.to_lowercase();
        for marker in [".part", "_part", "-part", " part", ".cd", "-cd", "_cd"] {
            if let Some(i) = lower.rfind(marker) {
                if lower[i + marker.len()..].chars().all(|c| c.is_ascii_digit()) && i > 0 {
                    name.truncate(i);
                    break;
                }
            }
        }
        if let Some((stem, num)) = name.rsplit_once('.') {
            // Split archives number their parts with exactly three digits (.001); "2024" is a year.
            if num.len() == 3 && num.chars().all(|c| c.is_ascii_digit()) && !stem.is_empty() {
                name = stem.to_string();
            }
        }
        let name = name.trim_end_matches([' ', '.', '-', '_']).to_string();
        if name.is_empty() { "Various files".into() } else { name }
    }

    fn is_filtered(&self, url: &str, settings: &LinkGrabberSettings) -> bool {
        // "!pattern" is an exception: matching links are always kept.
        let pats = settings.link_filter.iter().map(|p| p.trim()).filter(|p| !p.is_empty());
        if pats.clone().any(|p| p.strip_prefix('!').is_some_and(|x| !x.is_empty() && wildcard(x, url))) {
            return false;
        }
        pats.filter(|p| !p.starts_with('!')).any(|p| wildcard(p, url))
    }

    fn rule_for<'a>(&self, filename: &str, settings: &'a LinkGrabberSettings) -> Option<&'a PackagizerRule> {
        settings.packagizer.iter().find(|r| !r.pattern.trim().is_empty() && wildcard(r.pattern.trim(), filename))
    }

    fn parse_container(&self, text: &str) -> Vec<String> {
        // .crawljob: "text=<links>" lines (one job may list several links separated by spaces);
        // anything else: every http(s)/magnet link in the text.
        let mut out: Vec<String> = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            let value = l.strip_prefix("text=").unwrap_or(l);
            for word in value.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
                let w = word.trim_matches(|c: char| c == '"' || c == '\'' || c == '<' || c == '>');
                if (w.starts_with("http://") || w.starts_with("https://") || w.starts_with("magnet:")) && !out.iter().any(|o| o == w) {
                    out.push(w.to_string());
                }
            }
        }
        out
    }
}

impl LinkGrabberServiceImpl {
    /// One row per video behind `page` (several for a playlist), or one saying why it can't be read.
    async fn videos_on(&self, page: &str) -> Vec<GrabbedLink> {
        match crate::services::VideoSiteServiceImpl.expand(page).await {
            Ok(entries) => entries.into_iter().map(GrabbedLink::from_video).collect(),
            // The title replaces the name once the video can be read; the reason is shown apart.
            Err(msg) => vec![GrabbedLink {
                filename: crate::services::VIDEO_PLACEHOLDER.to_string(),
                state: LinkState::Offline,
                package: "Video sites".into(),
                error: Some(msg),
                ..GrabbedLink::new(page.to_string())
            }],
        }
    }

    /// Asks the server about one link, with the site's own rules (proxy, cookies, user agent).
    async fn check_one(&self, url: String, found_on: Option<&str>) -> Checked {
        let mut link = GrabbedLink { found_on: found_on.map(str::to_string), ..GrabbedLink::new(url) };
        if link.url.starts_with("magnet:") || !link.url.starts_with("http") {
            link.filename = crate::services::r#impl::queue_service_impl::torrent_display_name(&link.url, &link.url);
            return Checked::Link(link);
        }
        link.filename = NetworkServiceImpl::extract_filename_from_url(&link.url);
        let answer = async {
            let client = NetworkServiceImpl::for_url(&link.url)?;
            if link.found_on.is_some() {
                client.set_request_details(crate::services::RequestDetails { referer: link.found_on.clone(), cookies: client.request_details().cookies });
            }
            client.probe(&link.url).await
        };
        match tokio::time::timeout(std::time::Duration::from_secs(20), answer).await {
            Ok(Ok(caps)) => {
                if crate::services::r#impl::network_service_impl::is_web_page(caps.content_type.as_deref()) {
                    return Checked::Page;
                }
                link.state = LinkState::Online;
                link.size = caps.content_length;
                if let Some(n) = caps.suggested_filename.map(|n| safe_name(&n)).filter(|n| !n.is_empty()) {
                    link.filename = n;
                }
                // "/photo?id=5" is named after what the server says it is.
                if link.category() == crate::utils::file_category::FileCategory::Other {
                    if let Some(ext) = caps.content_type.as_deref().and_then(crate::utils::file_category::media_extension) {
                        link.filename = format!("{}.{}", link.filename.trim_end_matches('.'), ext);
                    }
                }
            }
            // Named like a file but answers with a page: on a page's list it is only a link to another page.
            Ok(Err(crate::exception::IdmException::Network(crate::exception::NetworkException::NotAFile(_)))) if link.found_on.is_some() => return Checked::Page,
            Ok(Err(e)) => {
                link.state = LinkState::Offline;
                link.error = Some(e.to_string());
            }
            Err(_) => link.error = Some("the server didn't answer in time".into()),
        }
        // A stream is saved as one video, not as its playlist.
        use crate::services::{DashServiceImpl, DashServiceTrait, HlsServiceImpl, HlsServiceTrait};
        let stream = if HlsServiceImpl.is_hls_url(&link.url) { Some("ts") } else { DashServiceImpl.is_dash_url(&link.url).then_some("mp4") };
        if let Some(ext) = stream {
            let stem = link.filename.rsplit_once('.').map_or(link.filename.as_str(), |(s, _)| s).to_string();
            let plain = ["", "index", "master", "playlist", "manifest", "download"].contains(&stem.to_ascii_lowercase().as_str());
            link.filename = format!("{}.{}", if plain { "video" } else { &stem }, ext);
            link.size = None;
        }
        Checked::Link(link)
    }

    /// Reads a web page and the frames inside it, and checks everything downloadable there.
    async fn links_on_page(&self, address: &str) -> Vec<GrabbedLink> {
        let read = |url: String, referer: Option<String>| async move {
            let client = NetworkServiceImpl::for_url(&url)?;
            if referer.is_some() {
                client.set_request_details(crate::services::RequestDetails { referer, cookies: client.request_details().cookies });
            }
            client.fetch_page(&url).await
        };
        let offline = |reason: String| {
            let mut l = GrabbedLink::new(address.to_string());
            l.filename = NetworkServiceImpl::extract_filename_from_url(address);
            l.state = LinkState::Offline;
            l.error = Some(reason);
            vec![l]
        };
        let (page, html) = match read(address.to_string(), None).await {
            Ok(p) => p,
            Err(e) => return offline(e.to_string()),
        };
        // (page it was found on, what it offers)
        let mut found = vec![(page.clone(), crate::utils::scan_page(&html, &page))];
        let frames: Vec<String> = found[0].1.frames.iter().take(8).cloned().collect();
        for f in frames {
            if let Ok(Ok((frame, html))) = tokio::time::timeout(std::time::Duration::from_secs(15), read(f, Some(page.clone()))).await {
                let links = crate::utils::scan_page(&html, &frame);
                found.push((frame, links));
            }
        }
        let title = safe_name(&found[0].1.title);
        let mut seen = std::collections::HashSet::new();
        let mut ask: Vec<(String, String)> = Vec::new();
        let mut videos: Vec<String> = Vec::new();
        for (on, links) in &found {
            let maybe = links.maybe.iter().take(MAX_MAYBE).chain(links.pictures.iter().take(MAX_MAYBE));
            ask.extend(links.files.iter().chain(maybe).filter(|u| seen.insert(u.to_string())).map(|u| (u.clone(), on.clone())));
            videos.extend(links.videos.iter().filter(|u| seen.insert(u.to_string())).cloned());
        }
        ask.truncate(MAX_PER_PAGE);
        videos.truncate(20);
        let mut rows: Vec<GrabbedLink> = futures::stream::iter(videos.into_iter().map(|v| async move { self.videos_on(&v).await })).buffered(3).collect::<Vec<_>>().await.into_iter().flatten().collect();
        let files = futures::stream::iter(ask.into_iter().map(|(u, on)| async move { self.check_one(u, Some(&on)).await })).buffered(12).collect::<Vec<_>>().await;
        rows.extend(files.into_iter().filter_map(|c| match c {
            Checked::Link(l) => Some(l),
            Checked::Page => None,
        }));
        // Nothing in the page itself, or a player that keeps its address to itself: yt-dlp
        // reads over a thousand more sites.
        use crate::utils::file_category::FileCategory as Kind;
        let plays = rows.iter().any(|r| r.state == LinkState::Online && matches!(r.category(), Kind::Video | Kind::Music));
        let only_pictures = rows.iter().all(|r| r.category() == Kind::Images);
        if (only_pictures || (!plays && found[0].1.player)) && crate::services::VideoSiteServiceImpl::yt_dlp().is_some() {
            if let Ok(more) = crate::services::VideoSiteServiceImpl.expand(&page).await {
                rows.extend(more.into_iter().filter(|e| e.url.starts_with("http")).map(GrabbedLink::from_video));
            }
        }
        if rows.is_empty() {
            return offline("no files, videos or magnet links were found on this page".into());
        }
        // Everything from one page belongs together, whatever each file is called.
        for r in &mut rows {
            r.found_on.get_or_insert_with(|| page.clone());
            if !title.is_empty() {
                r.package = title.clone();
            }
        }
        rows
    }

    /// Checks links (8 at a time): file name, size and whether they answer. Filtered links
    /// are dropped; packagizer rules set the package and folder.
    pub async fn check(&self, urls: Vec<String>, settings: &LinkGrabberSettings) -> Vec<GrabbedLink> {
        let urls: Vec<String> = urls
            .into_iter()
            .map(|u| crate::config::apply_replace_rules(&u, &settings.url_rewrite))
            .filter(|u| !self.is_filtered(u, settings))
            .collect();
        // Crawler rules: leave links out, or open pages and take the files linked there.
        let mut expanded: Vec<String> = Vec::new();
        for u in urls {
            match settings.crawler_rules.iter().find(|r| !r.pattern.trim().is_empty() && wildcard(r.pattern.trim(), &u)) {
                Some(r) if r.action == crate::constants::CrawlAction::Skip => {}
                Some(r) => {
                    let exts = crate::services::GrabberServiceImpl::parse_extensions(&r.file_types);
                    match crate::services::GrabberServiceImpl.crawl(&u, 0, 1, &exts, |_| {}).await {
                        Ok(found) if !found.is_empty() => expanded.extend(found),
                        _ => expanded.push(u),
                    }
                }
                None => expanded.push(u),
            }
        }
        let urls = expanded;
        // Video-site pages (and playlists / channels) become one row per video.
        let (pages, urls): (Vec<String>, Vec<String>) =
            urls.into_iter().partition(|u| crate::services::VideoSiteServiceTrait::is_video_page(&crate::services::VideoSiteServiceImpl, u));
        let videos: Vec<GrabbedLink> =
            futures::stream::iter(pages.into_iter().map(|p| async move { self.videos_on(&p).await })).buffered(3).collect::<Vec<_>>().await.into_iter().flatten().collect();
        // Links are asked 8 at a time; ordinary web pages are read and give the files on them.
        let checks: Vec<GrabbedLink> = futures::stream::iter(urls.into_iter().map(|url| async move {
            match self.check_one(url.clone(), None).await {
                Checked::Link(l) => vec![l],
                Checked::Page => self.links_on_page(&url).await,
            }
        }))
        .buffered(8)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .flatten()
        .filter(|l| !self.is_filtered(&l.url, settings))
        .collect();
        let mut seen = std::collections::HashSet::new();
        videos
            .into_iter()
            .chain(checks)
            .filter(|l| seen.insert(l.url.clone()))
            .map(|mut l| {
                let rule = settings.packagizer.iter().find(|r| {
                    !r.pattern.trim().is_empty()
                        && wildcard(r.pattern.trim(), &l.filename)
                        && (r.host.trim().is_empty() || wildcard(&r.host.trim().to_ascii_lowercase(), &l.host.to_ascii_lowercase()))
                });
                match rule {
                    Some(r) => {
                        if !r.package.trim().is_empty() {
                            l.package = r.package.trim().to_string();
                        } else if l.package.is_empty() {
                            l.package = self.package_name(&l.filename);
                        }
                        l.folder = r.folder.trim().to_string();
                        if !r.rename.trim().is_empty() {
                            l.filename = packagizer_rename(r.rename.trim(), &l.filename, &l.host);
                        }
                    }
                    // Videos and files from a page already know their package.
                    None if l.package.is_empty() => l.package = self.package_name(&l.filename),
                    None => {}
                }
                l
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_packages() {
        let g = LinkGrabberServiceImpl;
        assert_eq!(g.package_name("Movie.2024.part01.rar"), "Movie.2024");
        assert_eq!(g.package_name("Movie.2024.part2.rar"), "Movie.2024");
        assert_eq!(g.package_name("backup.7z.001"), "backup");
        assert_eq!(g.package_name("linux-6.1.tar.gz"), "linux-6.1");
        assert_eq!(g.package_name("Album-cd2.zip"), "Album");
        assert_eq!(g.package_name("readme.txt"), "readme");
    }

    #[test]
    fn filters_rules_and_containers() {
        assert!(wildcard("*.iso", "Ubuntu.ISO"));
        assert!(wildcard("*example.com/ads/*", "https://cdn.example.com/ads/x.zip"));
        assert!(!wildcard("*.iso", "a.zip"));
        assert!(wildcard("file?.bin", "file7.bin"));
        let s = LinkGrabberSettings {
            link_filter: vec!["*/ads/*".into()],
            packagizer: vec![PackagizerRule { pattern: "*.iso".into(), folder: "D:\\ISOs".into(), ..Default::default() }],
            ..Default::default()
        };
        let g = LinkGrabberServiceImpl;
        assert!(g.is_filtered("https://x/ads/a.zip", &s));
        assert_eq!(g.rule_for("ubuntu.iso", &s).map(|r| r.folder.as_str()), Some("D:\\ISOs"));
        let job = "# crawljob\ntext=https://a/1.zip https://a/2.zip\npackageName=x\nmagnet:?xt=urn:btih:abc\n";
        assert_eq!(g.parse_container(job), vec!["https://a/1.zip", "https://a/2.zip", "magnet:?xt=urn:btih:abc"]);
    }

    #[tokio::test]
    async fn checks_links_over_http() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { return };
                tokio::spawn(async move {
                    let mut b = [0u8; 2048];
                    let n = s.read(&mut b).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&b[..n]).to_string();
                    let resp = if req.contains("/ok.part1.rar") {
                        "HTTP/1.1 200 OK\r\nContent-Length: 1234\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    };
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        let s = LinkGrabberSettings { link_filter: vec!["*/blocked/*".into()], packagizer: Vec::new(), ..Default::default() };
        let out = LinkGrabberServiceImpl
            .check(vec![format!("{}/ok.part1.rar", base), format!("{}/gone.zip", base), format!("{}/blocked/x.zip", base)], &s)
            .await;
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].state, out[0].size, out[0].package.as_str()), (LinkState::Online, Some(1234), "ok"));
        assert_eq!(out[1].state, LinkState::Offline);
    }
}

#[cfg(test)]
mod filter_exception_tests {
    use super::*;

    #[test]
    fn exceptions_keep_matching_links() {
        let s = LinkGrabberSettings { link_filter: vec!["*.example/ads/*".into(), "!*/ads/keep.zip".into()], ..Default::default() };
        let g = LinkGrabberServiceImpl;
        assert!(g.is_filtered("https://site.example/ads/banner.gif", &s));
        assert!(!g.is_filtered("https://site.example/ads/keep.zip", &s));
        assert!(!g.is_filtered("https://site.example/files/a.zip", &s));
    }
}

/// Packagizer rename template: {name} (without extension), {ext}, {host}, {date}.
pub(crate) fn packagizer_rename(template: &str, filename: &str, host: &str) -> String {
    let (stem, ext) = match filename.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e),
        _ => (filename, ""),
    };
    let out = template
        .replace("{name}", stem)
        .replace("{ext}", ext)
        .replace("{host}", host)
        .replace("{date}", &chrono::Local::now().format("%Y-%m-%d").to_string());
    let clean: String = out.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    if clean.trim().is_empty() { filename.to_string() } else { clean.trim().to_string() }
}

#[cfg(test)]
mod rename_tests {
    use super::packagizer_rename;

    #[test]
    fn renames_with_template() {
        assert_eq!(packagizer_rename("{host} - {name}.{ext}", "movie.mkv", "cdn.example"), "cdn.example - movie.mkv");
        assert_eq!(packagizer_rename("a/b.{ext}", "x.zip", "h"), "a_b.zip");
        assert_eq!(packagizer_rename("", "x.zip", "h"), "x.zip");
    }
}
