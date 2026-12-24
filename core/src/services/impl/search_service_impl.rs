use crate::constants::SearchCategory;
use crate::services::SearchServiceTrait;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// One hit from a search plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    pub title: String,
    /// Magnet link, or the address of a .torrent file.
    pub link: String,
    pub size: u64,
    pub seeders: u32,
    pub leechers: u32,
    /// Plugin (site) it came from.
    pub source: String,
    /// The result's page on the site (may be empty).
    pub page: String,
    /// When it was published, as the site wrote it (may be empty).
    pub published: String,
}

/// A search plugin: a JSON file in the app's `search_plugins` folder.
///
/// ```json
/// {
///   "name": "Example", "url": "https://example.org",
///   "search": "https://example.org/api?q={query}&cat={category}&page={page}",
///   "categories": { "all": "", "movies": "201" },
///   "type": "json",
///   "results": "data.items",
///   "fields": { "name": "title", "link": "magnet", "size": "size", "seeds": "seeders",
///               "leech": "leechers", "page": "url", "hash": "info_hash" },
///   "link": "magnet:?xt=urn:btih:{hash}&dn={name}"
/// }
/// ```
/// `"type": "html"` uses `"row"` instead: a regular expression with named groups
/// (name, link, size, seeds, leech, page, hash, date) matched once per result.
/// Optional: "version" ("1.2"), "update" (address of the newest copy of the file) and
/// "settings" ({"api_key": ""}): values the user fills in under the plugin, used in the
/// search address as {setting:api_key}. Category values are inserted as written.
/// `"filter": true` is for sites that publish one plain list: "search" is its address (no
/// {query}), and only results with every word of the search in their name are kept.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchPlugin {
    /// File name without .json.
    pub id: String,
    pub name: String,
    pub url: String,
    pub search: String,
    pub categories: HashMap<String, String>,
    pub html: bool,
    pub results_path: String,
    pub fields: HashMap<String, String>,
    pub row: String,
    pub link_template: String,
    pub enabled: bool,
    /// "1.2"; compared by Check for updates.
    pub version: String,
    /// Where updates of this plugin are fetched ("update" in the file, or the address it
    /// was installed from).
    pub update_url: String,
    /// Values the user fills in (e.g. a server address or key), used as {setting:name}.
    pub settings: Vec<(String, String)>,
    /// The address answers with a whole list, so the search words are matched here.
    pub filter: bool,
}

pub struct SearchServiceImpl;

/// Plugins that come with the app: file name, description, contents. They are offered in the
/// Add dialog and never installed on their own.
pub const READY_PLUGINS: [(&str, &str, &str); 20] = [
    ("internet-archive", "Internet Archive: free films, music, books and software", include_str!("../../../../docs/desktop/search-plugins/internet-archive.json")),
    ("foss-torrents", "FOSS Torrents: free programs, games and operating systems", include_str!("../../../../docs/desktop/search-plugins/foss-torrents.json")),
    ("linuxtracker", "LinuxTracker: Linux systems of every kind", include_str!("../../../../docs/desktop/search-plugins/linuxtracker.json")),
    ("torrents-csv", "torrents-csv: an open index of torrents", include_str!("../../../../docs/desktop/search-plugins/torrents-csv.json")),
    ("kiwix", "Kiwix: Wikipedia and other sites to read offline", include_str!("../../../../docs/desktop/search-plugins/kiwix.json")),
    ("academic-torrents", "Academic Torrents: research data, courses and papers", include_str!("../../../../docs/desktop/search-plugins/academic-torrents.json")),
    ("webtorrent", "WebTorrent: free films and music to try", include_str!("../../../../docs/desktop/search-plugins/webtorrent.json")),
    ("openstreetmap", "OpenStreetMap: maps of the whole world", include_str!("../../../../docs/desktop/search-plugins/openstreetmap.json")),
    ("libreoffice", "LibreOffice: the office suite, for every system", include_str!("../../../../docs/desktop/search-plugins/libreoffice.json")),
    ("ubuntu", "Ubuntu: every Ubuntu edition, from its own tracker", include_str!("../../../../docs/desktop/search-plugins/ubuntu.json")),
    ("debian", "Debian: the current live systems", include_str!("../../../../docs/desktop/search-plugins/debian.json")),
    ("arch-linux", "Arch Linux: the monthly releases", include_str!("../../../../docs/desktop/search-plugins/arch-linux.json")),
    ("kali-linux", "Kali Linux: the current release", include_str!("../../../../docs/desktop/search-plugins/kali-linux.json")),
    ("rocky-linux", "Rocky Linux: the current release", include_str!("../../../../docs/desktop/search-plugins/rocky-linux.json")),
    ("almalinux", "AlmaLinux: the current release", include_str!("../../../../docs/desktop/search-plugins/almalinux.json")),
    ("artix-linux", "Artix Linux: the current images", include_str!("../../../../docs/desktop/search-plugins/artix-linux.json")),
    ("devuan", "Devuan: every release", include_str!("../../../../docs/desktop/search-plugins/devuan.json")),
    ("qubes-os", "Qubes OS: every release", include_str!("../../../../docs/desktop/search-plugins/qubes-os.json")),
    ("jackett", "Jackett: uses your own Jackett server (address and API key)", include_str!("../../../../docs/desktop/search-plugins/jackett.json")),
    ("prowlarr", "Prowlarr: uses your own Prowlarr server (address and API key)", include_str!("../../../../docs/desktop/search-plugins/prowlarr.json")),
];

/// The plugin list in the project's repository. RIDE reads it when the Plugins window opens, so
/// plugins added there can be installed without a new version of the app.
const CATALOG_URL: &str = "https://raw.githubusercontent.com/nishanth-kj/Rapid-Internet-Download-Engine/main/docs/desktop/search-plugins/index.json";

/// One line of the plugin list.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct CatalogPlugin {
    pub id: String,
    /// "Name: what it finds".
    pub about: String,
    /// Who made it, when it isn't this project.
    #[serde(default)]
    pub by: String,
    /// The plugin's file: a name next to the list, or a full https address.
    pub file: String,
}

/// Value at a dotted path ("data.items", "0.name"); "" = the value itself.
fn at<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut cur = v;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        cur = match cur {
            serde_json::Value::Array(a) => a.get(part.parse::<usize>().ok()?)?,
            other => other.get(part)?,
        };
    }
    Some(cur)
}

fn as_text(v: Option<&serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// "1.4 GiB", "700 MB", "123456" -> bytes.
fn size_bytes(text: &str) -> u64 {
    let t = text.trim().replace(',', "").replace('\u{a0}', " ").to_ascii_uppercase().replace("IB", "B");
    if let Ok(n) = t.parse::<f64>() {
        return n.max(0.0) as u64;
    }
    for (unit, mul) in [("TB", 1u64 << 40), ("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1 << 10), ("B", 1)] {
        if let Some(num) = t.strip_suffix(unit) {
            if let Ok(n) = num.trim().parse::<f64>() {
                return (n * mul as f64) as u64;
            }
        }
    }
    0
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ")
}

impl SearchServiceTrait for SearchServiceImpl {
    fn parse_plugin(&self, id: &str, json: &str) -> Result<SearchPlugin, String> {
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("not a plugin file: {}", e))?;
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let map = |k: &str| -> HashMap<String, String> {
            v.get(k)
                .and_then(|x| x.as_object())
                .map(|o| o.iter().map(|(a, b)| (a.clone(), b.as_str().map(str::to_string).unwrap_or_else(|| b.to_string()))).collect())
                .unwrap_or_default()
        };
        let p = SearchPlugin {
            id: id.to_string(),
            name: text("name"),
            url: text("url"),
            search: text("search"),
            categories: map("categories"),
            html: text("type").eq_ignore_ascii_case("html"),
            results_path: text("results"),
            fields: map("fields"),
            row: text("row"),
            link_template: text("link"),
            enabled: true,
            version: text("version"),
            update_url: text("update"),
            filter: v.get("filter").and_then(|x| x.as_bool()).unwrap_or(false),
            settings: v
                .get("settings")
                .and_then(|x| x.as_object())
                .map(|o| o.iter().map(|(k, val)| (k.clone(), val.as_str().unwrap_or("").to_string())).collect())
                .unwrap_or_default(),
        };
        if p.name.is_empty() {
            return Err("the plugin has no \"name\"".into());
        }
        let resolved = Self::fill_settings(&p.search, &p.settings, Some("http://example"));
        if !(resolved.starts_with("https://") || resolved.starts_with("http://")) || !(p.filter || p.search.contains("{query}")) {
            return Err("\"search\" must be an http(s) address containing {query} (or set \"filter\" for a plain list)".into());
        }
        if p.html {
            regex::Regex::new(&p.row).map_err(|e| format!("\"row\" isn't a valid pattern: {}", e))?;
        } else if !p.fields.contains_key("name") || !(p.fields.contains_key("link") || p.fields.contains_key("hash") || !p.link_template.is_empty()) {
            return Err("\"fields\" needs \"name\" and a \"link\" (or \"hash\" with a \"link\" template)".into());
        }
        Ok(p)
    }

    fn search_url(&self, plugin: &SearchPlugin, query: &str, category: SearchCategory) -> Option<String> {
        let cat = if plugin.categories.is_empty() {
            String::new()
        } else {
            plugin.categories.get(category.key()).cloned()?
        };
        Some(
            Self::fill_settings(&plugin.search, &plugin.settings, None)
                .replace("{query}", &urlencoding::encode(query.trim()))
                .replace("{category}", &cat)
                .replace("{page}", "1"),
        )
    }

    fn parse_results(&self, plugin: &SearchPlugin, body: &str, query: &str) -> Vec<SearchResult> {
        let words: Vec<String> = if plugin.filter { query.split_whitespace().map(str::to_lowercase).collect() } else { Vec::new() };
        let wanted = |row: &HashMap<String, String>| {
            let name = row.get("name").map(|n| n.to_lowercase()).unwrap_or_default();
            words.iter().all(|w| name.contains(w.as_str()))
        };
        // One map of field -> text per result, from JSON or from the row pattern.
        let mut rows: Vec<HashMap<String, String>> = Vec::new();
        if plugin.html {
            let Ok(re) = regex::Regex::new(&plugin.row) else { return Vec::new() };
            for caps in re.captures_iter(body) {
                let mut m = HashMap::new();
                for name in re.capture_names().flatten() {
                    if let Some(c) = caps.name(name) {
                        m.insert(name.to_string(), html_unescape(c.as_str().trim()));
                    }
                }
                rows.push(m);
                if rows.last().is_some_and(|r| !wanted(r)) {
                    rows.pop();
                }
                if rows.len() == 500 {
                    break;
                }
            }
        } else {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
            let Some(list) = at(&v, &plugin.results_path).and_then(|x| x.as_array()) else { return Vec::new() };
            for item in list {
                if rows.len() == 500 {
                    break;
                }
                // "MagnetUri|Link": the first path with a value.
                rows.push(
                    plugin
                        .fields
                        .iter()
                        .map(|(field, paths)| {
                            let v = paths.split('|').map(|p| as_text(at(item, p.trim()))).find(|v| !v.is_empty() && v != "null").unwrap_or_default();
                            (field.clone(), v)
                        })
                        .collect(),
                );
                if rows.last().is_some_and(|r| !wanted(r)) {
                    rows.pop();
                }
            }
        }
        rows.into_iter()
            .filter_map(|r| {
                let get = |k: &str| r.get(k).cloned().unwrap_or_default();
                let mut link = get("link");
                if !plugin.link_template.is_empty() && (link.is_empty() || plugin.link_template.contains("{link}")) {
                    if plugin.link_template.contains("{hash}") && get("hash").is_empty() {
                        return None;
                    }
                    link = plugin
                        .link_template
                        .replace("{hash}", &get("hash"))
                        .replace("{name}", &urlencoding::encode(&get("name")))
                        .replace("{link}", &link);
                }
                // Relative links / pages are joined with the site address.
                let absolute = |s: String| -> String {
                    if s.is_empty() || s.starts_with("magnet:") || s.starts_with("http") {
                        s
                    } else {
                        url::Url::parse(&plugin.url).and_then(|b| b.join(&s)).map(|u| u.to_string()).unwrap_or(s)
                    }
                };
                let link = absolute(link);
                if get("name").is_empty() || !(link.starts_with("magnet:") || link.starts_with("http://") || link.starts_with("https://")) {
                    return None;
                }
                Some(SearchResult {
                    title: get("name"),
                    link,
                    size: size_bytes(&get("size")),
                    seeders: get("seeds").trim().parse().unwrap_or(0),
                    leechers: get("leech").trim().parse().unwrap_or(0),
                    source: plugin.name.clone(),
                    page: absolute(get("page")),
                    // "2015-05-17T16:37:22Z" -> "2015-05-17"; other formats are kept as written.
                    published: {
                        let d = get("date");
                        if d.len() > 10 && d.is_char_boundary(10) && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-' {
                            d[..10].to_string()
                        } else if let Some(t) = d.parse::<i64>().ok().filter(|t| *t > 100_000_000) {
                            // Unix time (seconds or milliseconds).
                            let secs = if t > 100_000_000_000 { t / 1000 } else { t };
                            chrono::DateTime::from_timestamp(secs, 0).map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or(d)
                        } else {
                            d
                        }
                    },
                })
            })
            .collect()
    }
}

impl SearchServiceImpl {
    /// Puts the plugin's settings into a template. Values that look like addresses go in as
    /// written; others are URL-encoded. `empty_as` stands in for blank values (checks).
    fn fill_settings(template: &str, settings: &[(String, String)], empty_as: Option<&str>) -> String {
        let mut out = template.to_string();
        for (k, v) in settings {
            let v = if v.trim().is_empty() { empty_as.unwrap_or("").to_string() } else { v.trim().to_string() };
            let v = if v.starts_with("http://") || v.starts_with("https://") { v.trim_end_matches('/').to_string() } else { urlencoding::encode(&v).into_owned() };
            out = out.replace(&format!("{{setting:{}}}", k), &v);
        }
        out
    }

    /// Saves one setting into the plugin's file.
    pub fn set_setting(&self, id: &str, name: &str, value: &str) -> Result<(), String> {
        let path = Self::plugins_dir().join(format!("{}.json", id));
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let settings = v.get_mut("settings").and_then(|s| s.as_object_mut()).ok_or("this plugin has no settings")?;
        settings.insert(name.to_string(), serde_json::Value::String(value.to_string()));
        std::fs::write(&path, serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }

    /// `%APPDATA%\RIDE\search_plugins`
    pub fn plugins_dir() -> PathBuf {
        crate::config::Config::app_data_dir().join("search_plugins")
    }

    /// Installed plugins (sorted by name); `disabled` lists ids that are switched off.
    /// Files that don't read as plugins are skipped.
    pub fn installed(&self, disabled: &[String]) -> Vec<SearchPlugin> {
        let mut out: Vec<SearchPlugin> = std::fs::read_dir(Self::plugins_dir())
            .map(|d| {
                d.flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if p.extension().and_then(|x| x.to_str()) != Some("json") {
                            return None;
                        }
                        let id = p.file_stem()?.to_string_lossy().into_owned();
                        let mut plugin = self.parse_plugin(&id, &std::fs::read_to_string(&p).ok()?).ok()?;
                        plugin.enabled = !disabled.contains(&id);
                        Some(plugin)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }

    /// "1.10" > "1.9"; missing parts count as 0.
    pub fn newer(a: &str, b: &str) -> bool {
        let parse = |s: &str| s.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
        let (x, y) = (parse(a), parse(b));
        for i in 0..x.len().max(y.len()) {
            let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
            if p != q {
                return p > q;
            }
        }
        false
    }

    /// Fetches each plugin's update address and replaces plugins that have a newer version.
    /// What the user filled in (server address, key) is kept.
    /// Returns the names that were updated and messages for the ones that couldn't be checked.
    pub async fn check_updates(&self) -> (Vec<String>, Vec<String>) {
        let mut updated = Vec::new();
        let mut errors = Vec::new();
        let client = match reqwest::Client::builder().timeout(Duration::from_secs(20)).build() {
            Ok(c) => c,
            Err(e) => return (updated, vec![e.to_string()]),
        };
        for p in self.installed(&[]) {
            if p.update_url.is_empty() {
                continue;
            }
            let text = match client.get(&p.update_url).send().await {
                Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
                Ok(r) => {
                    errors.push(format!("{}: the update address answered {}", p.name, r.status()));
                    continue;
                }
                Err(e) => {
                    errors.push(format!("{}: {}", p.name, e.without_url()));
                    continue;
                }
            };
            match self.parse_plugin(&p.id, &text) {
                Ok(new) if Self::newer(&new.version, &p.version) => {
                    let json = Self::keep_settings(&Self::remember_update_url(&text, &p.update_url), &p.settings);
                    match std::fs::write(Self::plugins_dir().join(format!("{}.json", p.id)), json) {
                        Ok(()) => updated.push(format!("{} {}", new.name, new.version)),
                        Err(e) => errors.push(format!("{}: {}", p.name, e)),
                    }
                }
                Ok(_) => {}
                Err(e) => errors.push(format!("{}: the update isn't a valid plugin ({})", p.name, e)),
            }
        }
        (updated, errors)
    }

    /// Adds "update": <url> to a plugin file that doesn't name one, so it can be updated later.
    fn remember_update_url(json: &str, url: &str) -> String {
        match serde_json::from_str::<serde_json::Value>(json) {
            Ok(serde_json::Value::Object(mut o)) if !o.contains_key("update") => {
                o.insert("update".into(), serde_json::Value::String(url.to_string()));
                serde_json::to_string_pretty(&serde_json::Value::Object(o)).unwrap_or_else(|_| json.to_string())
            }
            _ => json.to_string(),
        }
    }

    /// Puts values the user already filled in into a newer copy of the plugin's file.
    fn keep_settings(json: &str, old: &[(String, String)]) -> String {
        let Ok(mut v) = serde_json::from_str::<serde_json::Value>(json) else { return json.to_string() };
        let Some(settings) = v.get_mut("settings").and_then(|s| s.as_object_mut()) else { return json.to_string() };
        for (name, value) in old.iter().filter(|(_, value)| !value.is_empty()) {
            if let Some(slot) = settings.get_mut(name) {
                *slot = serde_json::Value::String(value.clone());
            }
        }
        serde_json::to_string_pretty(&v).unwrap_or_else(|_| json.to_string())
    }

    /// A GitHub file page is a web page around the file; this is the file's own address.
    fn file_address(url: &str) -> String {
        match url.strip_prefix("https://github.com/").and_then(|rest| rest.split_once("/blob/")) {
            Some((repo, path)) if repo.matches('/').count() == 1 => format!("https://raw.githubusercontent.com/{repo}/{path}"),
            _ => url.to_string(),
        }
    }

    /// Checks a plugin's text and saves it into the plugins folder. Returns its name.
    /// Installing it again keeps the settings the user filled in.
    pub fn install(&self, file_name_hint: &str, json: &str) -> Result<String, String> {
        let stem: String = file_name_hint
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("plugin")
            .trim_end_matches(".json")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let stem = if stem.is_empty() { "plugin".to_string() } else { stem };
        let plugin = self.parse_plugin(&stem, json)?;
        let dir = Self::plugins_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{}.json", stem));
        let old = std::fs::read_to_string(&path).ok().and_then(|t| self.parse_plugin(&stem, &t).ok());
        let json = Self::keep_settings(json, &old.map(|p| p.settings).unwrap_or_default());
        std::fs::write(path, json).map_err(|e| e.to_string())?;
        Ok(plugin.name)
    }

    /// Reads the repository's plugin list. Entries that make no sense are left out.
    pub fn parse_catalog(&self, json: &str, address: &str) -> Result<Vec<CatalogPlugin>, String> {
        let rows: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|e| format!("the plugin list can't be read: {e}"))?;
        let base = reqwest::Url::parse(address).map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .filter_map(|r| serde_json::from_value::<CatalogPlugin>(r).ok())
            .filter_map(|mut p| {
                let safe = !p.id.is_empty() && p.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
                let file = base.join(&p.file).ok().filter(|u| u.scheme() == base.scheme() || u.scheme() == "https")?;
                p.file = file.to_string();
                (safe && !p.about.trim().is_empty()).then_some(p)
            })
            .collect())
    }

    /// The plugin list as it is in the repository now.
    pub async fn catalog(&self) -> Result<Vec<CatalogPlugin>, String> {
        self.catalog_from(CATALOG_URL).await
    }

    pub async fn catalog_from(&self, address: &str) -> Result<Vec<CatalogPlugin>, String> {
        self.parse_catalog(&Self::download_text(address).await?, address)
    }

    /// Installs a plugin from the list under its own id.
    pub async fn install_listed(&self, plugin: &CatalogPlugin) -> Result<String, String> {
        let text = Self::download_text(&plugin.file).await?;
        self.install(&plugin.id, &Self::remember_update_url(&text, &plugin.file))
    }

    /// Downloads a plugin file and installs it.
    pub async fn install_from_url(&self, url: &str) -> Result<String, String> {
        let url = Self::file_address(url);
        let url = url.as_str();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("The plugin address must start with http:// or https://".into());
        }
        let text = Self::download_text(url).await?;
        self.install(url.split('?').next().unwrap_or(url), &Self::remember_update_url(&text, url))
    }

    async fn download_text(url: &str) -> Result<String, String> {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
        let resp = client.get(url).send().await.map_err(|e| e.without_url().to_string())?;
        if !resp.status().is_success() {
            return Err(format!("the address answered {}", resp.status()));
        }
        let text = resp.text().await.map_err(|e| e.to_string())?;
        if text.len() > 256 * 1024 {
            return Err("that file is too big to be a plugin".into());
        }
        Ok(text)
    }

    /// True while a value the user has to fill in (an API key, for example) is empty.
    pub fn needs_setup(plugin: &SearchPlugin) -> bool {
        plugin.settings.iter().any(|(_, v)| v.trim().is_empty())
    }

    pub fn remove(&self, id: &str) {
        let _ = std::fs::remove_file(Self::plugins_dir().join(format!("{}.json", id)));
    }

    /// Asks every given plugin at once (60 s each at most). Results with the most seeders first, and
    /// one message per plugin that failed.
    pub async fn search(&self, plugins: &[SearchPlugin], query: &str, category: SearchCategory) -> (Vec<SearchResult>, Vec<String>) {
        let client = match reqwest::Client::builder()
            // Some sites send one big list: that may take a while, silence may not.
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36")
            .build()
        {
            Ok(c) => c,
            Err(e) => return (Vec::new(), vec![e.to_string()]),
        };
        let jobs = plugins.iter().filter_map(|p| {
            let url = self.search_url(p, query, category)?;
            let client = client.clone();
            let p = p.clone();
            Some(async move {
                let resp = client.get(&url).send().await.map_err(|e| format!("{}: {}", p.name, e.without_url()))?;
                if !resp.status().is_success() {
                    return Err(format!("{}: the site answered {}", p.name, resp.status()));
                }
                let body = resp.text().await.map_err(|e| format!("{}: {}", p.name, e.without_url()))?;
                Ok(SearchServiceImpl.parse_results(&p, &body, query))
            })
        });
        let mut results = Vec::new();
        let mut errors = Vec::new();
        for r in futures::future::join_all(jobs).await {
            match r {
                Ok(mut v) => results.append(&mut v),
                Err(e) => errors.push(e),
            }
        }
        results.sort_by(|a, b| b.seeders.cmp(&a.seeders).then(b.size.cmp(&a.size)));
        (results, errors)
    }

    /// Turns a result link into something the queue can add: a magnet link as is, or a
    /// .torrent file fetched and saved under the app's `torrents/search/` folder. A .torrent
    /// address that redirects to a magnet link is followed.
    pub async fn resolve(&self, link: &str) -> Result<String, String> {
        if link.starts_with("magnet:") {
            return Ok(link.to_string());
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let mut url = link.to_string();
        for _ in 0..5 {
            let resp = client.get(&url).send().await.map_err(|e| e.without_url().to_string())?;
            if resp.status().is_redirection() {
                let next = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or("The site redirected without an address")?;
                if next.starts_with("magnet:") {
                    return Ok(next.to_string());
                }
                url = reqwest::Url::parse(&url).and_then(|u| u.join(next)).map_err(|e| e.to_string())?.to_string();
                continue;
            }
            if !resp.status().is_success() {
                return Err(format!("The site answered {}", resp.status()));
            }
            let bytes = resp.bytes().await.map_err(|e| e.without_url().to_string())?;
            // A .torrent file is a bencoded dictionary with an "info" key.
            if bytes.len() > 10 * 1024 * 1024 || !bytes.starts_with(b"d") || !bytes.windows(6).any(|w| w == b"4:info") {
                return Err("The link didn't return a .torrent file".into());
            }
            let dir: PathBuf = crate::config::Config::app_data_dir().join("torrents").join("search");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let digest = <sha2::Sha256 as sha2::Digest>::digest(&bytes);
            let name = format!("{}.torrent", digest.iter().take(10).map(|b| format!("{:02x}", b)).collect::<String>());
            let path = dir.join(name);
            std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
            return Ok(path.to_string_lossy().into_owned());
        }
        Err("Too many redirects".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON_PLUGIN: &str = r#"{
        "name": "Archive", "url": "https://archive.example",
        "search": "https://archive.example/s?q={query}&c={category}",
        "categories": {"all": "", "movies": "movies"},
        "type": "json", "results": "response.docs",
        "fields": {"name": "title", "hash": "btih", "size": "item_size", "seeds": "s", "page": "identifier"},
        "link": "magnet:?xt=urn:btih:{hash}&dn={name}"
    }"#;

    const HTML_PLUGIN: &str = r#"{
        "name": "Rows", "url": "https://rows.example",
        "search": "https://rows.example/search/{query}",
        "type": "html",
        "row": "<tr><td><a href=\"(?P<page>[^\"]+)\">(?P<name>[^<]+)</a></td><td>(?P<size>[^<]+)</td><td>(?P<seeds>\\d+)</td><td>(?P<leech>\\d+)</td><td><a href=\"(?P<link>magnet:[^\"]+)\">"
    }"#;

    #[test]
    fn reads_json_plugins() {
        let s = SearchServiceImpl;
        let p = s.parse_plugin("archive", JSON_PLUGIN).unwrap();
        assert_eq!(s.search_url(&p, "big buck", SearchCategory::Movies).unwrap(), "https://archive.example/s?q=big%20buck&c=movies");
        assert!(s.search_url(&p, "x", SearchCategory::Games).is_none(), "category the plugin lacks");
        let body = r#"{"response":{"docs":[
            {"title":"Big Buck Bunny","btih":"abc123","item_size":1048576,"s":"12","identifier":"/details/bbb"},
            {"title":"No hash"}
        ]}}"#;
        let r = s.parse_results(&p, body, "");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].link, "magnet:?xt=urn:btih:abc123&dn=Big%20Buck%20Bunny");
        assert_eq!((r[0].size, r[0].seeders), (1048576, 12));
        assert_eq!(r[0].page, "https://archive.example/details/bbb");
    }

    #[test]
    fn reads_html_plugins() {
        let s = SearchServiceImpl;
        let p = s.parse_plugin("rows", HTML_PLUGIN).unwrap();
        let body = r#"<table><tr><td><a href="/t/1">Ubuntu 24.04 &amp; more</a></td><td>5.7 GiB</td><td>321</td><td>9</td><td><a href="magnet:?xt=urn:btih:def">m</a></td></tr></table>"#;
        let r = s.parse_results(&p, body, "");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].title, "Ubuntu 24.04 & more");
        assert_eq!((r[0].seeders, r[0].leechers), (321, 9));
        assert_eq!(r[0].size, (5.7 * (1u64 << 30) as f64) as u64);
        assert_eq!(r[0].page, "https://rows.example/t/1");
    }

    #[test]
    fn shipped_plugin_files_work() {
        let s = SearchServiceImpl;
        let csv = s.parse_plugin("torrents-csv", include_str!("../../../../docs/desktop/search-plugins/torrents-csv.json")).unwrap();
        let r = s.parse_results(&csv, r#"{"torrents":[{"infohash":"232c","name":"Ubuntu Bible","size_bytes":8554738,"created_unix":1784214068,"seeders":27,"leechers":0}]}"#, "");
        assert_eq!(r[0].link, "magnet:?xt=urn:btih:232c&dn=Ubuntu%20Bible");
        assert_eq!((r[0].size, r[0].seeders), (8554738, 27));
        assert!(r[0].published.starts_with("2026-"), "{}", r[0].published);

        let mut j = s.parse_plugin("jackett", include_str!("../../../../docs/desktop/search-plugins/jackett.json")).unwrap();
        assert_eq!(j.settings.len(), 2);
        j.settings = vec![("address".into(), "http://10.0.0.5:9117/".into()), ("api_key".into(), "k&1".into())];
        assert_eq!(
            s.search_url(&j, "ubuntu iso", SearchCategory::Movies).unwrap(),
            "http://10.0.0.5:9117/api/v2.0/indexers/all/results?apikey=k%261&Query=ubuntu%20iso&Category[]=2000"
        );
        let body = r#"{"Results":[
            {"Title":"A","MagnetUri":null,"Link":"http://127.0.0.1:9117/dl/a.torrent","Size":10,"Seeders":3,"Peers":4,"Details":"http://x/a","PublishDate":"2024-01-02T00:00:00"},
            {"Title":"B","MagnetUri":"magnet:?xt=urn:btih:bb","Link":"http://x/b","Size":20,"Seeders":9,"Peers":1}
        ]}"#;
        let r = s.parse_results(&j, body, "");
        assert_eq!(r[0].link, "http://127.0.0.1:9117/dl/a.torrent", "falls back to Link");
        assert_eq!(r[1].link, "magnet:?xt=urn:btih:bb", "magnet first");
        assert_eq!(r[0].published, "2024-01-02");

        let ia = s.parse_plugin("internet-archive", include_str!("../../../../docs/desktop/search-plugins/internet-archive.json")).unwrap();
        let url = s.search_url(&ia, "bunny OR hare", SearchCategory::Movies).unwrap();
        assert!(url.contains("q=(bunny%20OR%20hare)%20AND") && url.contains("%20AND%20mediatype%3Amovies&"), "{url}");
    }

    #[test]
    fn compares_versions() {
        assert!(SearchServiceImpl::newer("1.10", "1.9"));
        assert!(SearchServiceImpl::newer("2", "1.9.9"));
        assert!(!SearchServiceImpl::newer("1.2", "1.2.0"));
        assert!(!SearchServiceImpl::newer("", "1.0"));
        let with = SearchServiceImpl::remember_update_url(r#"{"name":"A"}"#, "https://x/a.json");
        assert!(with.contains("\"update\": \"https://x/a.json\""));
        let keeps = SearchServiceImpl::remember_update_url(r#"{"name":"A","update":"https://y"}"#, "https://x");
        assert!(keeps.contains("https://y") && !keeps.contains("https://x"));
    }

    #[test]
    fn rejects_bad_plugins() {
        let s = SearchServiceImpl;
        assert!(s.parse_plugin("x", "not json").is_err());
        assert!(s.parse_plugin("x", r#"{"name":"A","search":"ftp://x/{query}"}"#).is_err());
        assert!(s.parse_plugin("x", r#"{"name":"A","search":"https://x/{query}","type":"html","row":"(?P<name"}"#).is_err());
        assert!(s.parse_plugin("x", r#"{"name":"A","search":"https://x/{query}","fields":{"size":"s"}}"#).is_err());
    }

    #[tokio::test]
    async fn searches_over_http_and_resolves() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { return };
                tokio::spawn(async move {
                    let mut b = [0u8; 4096];
                    let n = sock.read(&mut b).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&b[..n]).to_string();
                    let path = req.split(' ').nth(1).unwrap_or("").to_string();
                    let resp = if path.starts_with("/api?q=linux") {
                        let body = r#"{"items":[{"t":"Linux A","h":"aa","sd":5},{"t":"Linux B","h":"bb","sd":50}]}"#;
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body)
                    } else if path == "/dl/m" {
                        "HTTP/1.1 302 Found\r\nLocation: magnet:?xt=urn:btih:def\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    } else {
                        "HTTP/1.1 500 Oops\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    };
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let s = SearchServiceImpl;
        let good = s
            .parse_plugin("good", &format!(r#"{{"name":"Good","url":"{0}","search":"{0}/api?q={{query}}","results":"items","fields":{{"name":"t","hash":"h","seeds":"sd"}},"link":"magnet:?xt=urn:btih:{{hash}}"}}"#, base))
            .unwrap();
        let broken = s.parse_plugin("broken", &format!(r#"{{"name":"Broken","search":"{0}/broken?q={{query}}","fields":{{"name":"t","link":"l"}}}}"#, base)).unwrap();
        let (results, errors) = s.search(&[good, broken], "linux", SearchCategory::All).await;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].seeders, 50, "most seeders first");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("Broken"));
        assert_eq!(s.resolve(&format!("{}/dl/m", base)).await.unwrap(), "magnet:?xt=urn:btih:def");
        assert_eq!(s.resolve("magnet:?xt=urn:btih:abc").await.unwrap(), "magnet:?xt=urn:btih:abc");
    }
}
