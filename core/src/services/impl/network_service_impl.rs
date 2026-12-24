use crate::exception::{IdmException, NetworkException, Result};
use crate::services::{NetworkServiceTrait, RemoteCapabilities};
use bytes::Bytes;
use futures::Stream;
use reqwest::header::{HeaderMap, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE, USER_AGENT};
use reqwest::Client;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tracing::{debug, info};
use url::Url;
use crate::services::*;

const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36 RIDE/1.0";

/// What a browser sent with a link: the page it came from and the site's cookies.
/// Many file hosts refuse a link without them (or send a web page instead of the file).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestDetails {
    pub referer: Option<String>,
    pub cookies: Option<String>,
}

impl RequestDetails {
    pub fn is_empty(&self) -> bool {
        self.referer.as_deref().unwrap_or("").trim().is_empty() && self.cookies.as_deref().unwrap_or("").trim().is_empty()
    }
}

#[derive(Clone)]
pub struct NetworkServiceImpl {
    client: Client,
    user_agent: String,
    /// (site, username, password) for HTTP sign-in.
    logins: std::sync::Arc<Vec<(crate::config::SiteLogin, String)>>,
    /// Referer and cookies sent with every request (shared by clones of this client).
    details: std::sync::Arc<parking_lot::RwLock<RequestDetails>>,
}

impl NetworkServiceImpl {
    /// A client configured from the saved settings (proxy, user agent, site logins).
    pub fn new() -> Result<Self> {
        let settings = crate::config::Config::load().get();
        Self::with_settings(&settings)
    }

    /// A client for one address: Options › Advanced site rules can give that site its own
    /// user agent and proxy.
    pub fn for_url(url: &str) -> Result<Self> {
        let settings = Self::settings_for(url);
        let host = Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
        let cookies = settings.site_rules.iter().find(|r| r.matches(&host)).map(|r| r.cookies.trim().to_string()).filter(|c| !c.is_empty());
        let client = Self::with_settings(&settings)?;
        if let Some(c) = cookies {
            client.set_request_details(RequestDetails { referer: None, cookies: Some(c) });
        }
        Ok(client)
    }

    /// The proxy in `settings` as one address with its sign-in, for helper programs. `None`:
    /// the system's own; empty: no proxy. A wrong address is an error, so nothing goes around
    /// the proxy by accident.
    pub(crate) fn proxy_address(settings: &crate::config::Settings) -> std::result::Result<Option<String>, String> {
        use crate::constants::ProxyMode;
        let p = &settings.proxy;
        let scheme = match p.mode {
            ProxyMode::System => return Ok(None),
            ProxyMode::None => return Ok(Some(String::new())),
            ProxyMode::Http => "http",
            ProxyMode::Socks5 => "socks5h",
        };
        let mut u = Url::parse(&format!("{}://{}:{}", scheme, p.host.trim(), p.port)).map_err(|e| format!("The proxy address in Options is wrong: {e}"))?;
        if !p.username.is_empty() {
            let pw = SecretServiceImpl.get(crate::config::SECRET_PROXY, &p.username).unwrap_or_default();
            let _ = u.set_username(&p.username);
            let _ = u.set_password(Some(&pw));
        }
        Ok(Some(u.to_string().trim_end_matches('/').to_string()))
    }

    /// The saved settings as they apply to one address (PAC script, site rules).
    pub(crate) fn settings_for(url: &str) -> crate::config::Settings {
        let mut settings = crate::config::Config::load().get();
        let host = Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
        // Proxy auto-config script (PAC / WPAD), asked per address.
        if !settings.proxy.pac_url.trim().is_empty() {
            use crate::services::PlatformServiceTrait;
            match crate::services::PlatformServiceImpl.pac_proxy(&settings.proxy.pac_url, url) {
                Some(Some(hp)) => {
                    if let Some((h, p)) = hp.rsplit_once(':') {
                        settings.proxy.mode = crate::constants::ProxyMode::Http;
                        settings.proxy.host = h.to_string();
                        settings.proxy.port = p.parse().unwrap_or(8080);
                        settings.proxy.bypass = String::new();
                    }
                }
                Some(None) => settings.proxy.mode = crate::constants::ProxyMode::None,
                None => {}
            }
        }
        if let Some(rule) = settings.site_rules.iter().find(|r| r.matches(&host)).cloned() {
            if !rule.user_agent.trim().is_empty() {
                settings.user_agent = rule.user_agent.trim().to_string();
            }
            let proxy = rule.proxy.trim();
            if proxy.eq_ignore_ascii_case("direct") {
                settings.proxy.mode = crate::constants::ProxyMode::None;
            } else if let Ok(u) = Url::parse(proxy) {
                settings.proxy.mode = if u.scheme().starts_with("socks") { crate::constants::ProxyMode::Socks5 } else { crate::constants::ProxyMode::Http };
                settings.proxy.host = u.host_str().unwrap_or_default().to_string();
                settings.proxy.port = u.port().unwrap_or(if u.scheme().starts_with("socks") { 1080 } else { 8080 });
                settings.proxy.username = u.username().to_string();
                settings.proxy.bypass = String::new();
            }
        }
        settings
    }

    pub fn with_settings(settings: &crate::config::Settings) -> Result<Self> {
        use crate::constants::ProxyMode;
        let to_err = |e: reqwest::Error| IdmException::Network(NetworkException::ConnectionFailed(e.to_string()));
        // Options › Advanced: time to connect, and the longest pause between pieces of data
        // (a whole-request limit would cut off big files).
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(settings.connect_timeout_secs.clamp(2, 300) as u64))
            .read_timeout(Duration::from_secs(settings.read_timeout_secs.clamp(5, 3600) as u64))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(16)
            .tcp_nodelay(true)
            // Cookies a site sets on the way (redirects, token pages) are sent back to it.
            .cookie_store(true);

        builder = match settings.ip_version {
            crate::constants::IpVersion::Ipv4 => builder.local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
            crate::constants::IpVersion::Ipv6 => builder.local_address(std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED)),
            crate::constants::IpVersion::Auto => builder,
        };
        let p = &settings.proxy;
        builder = match p.mode {
            ProxyMode::None => builder.no_proxy(),
            // reqwest reads HTTP_PROXY / HTTPS_PROXY / ALL_PROXY / NO_PROXY by default.
            ProxyMode::System => builder,
            ProxyMode::Http | ProxyMode::Socks5 => {
                let scheme = if p.mode == ProxyMode::Http { "http" } else { "socks5h" };
                let mut proxy = reqwest::Proxy::all(format!("{}://{}:{}", scheme, p.host.trim(), p.port)).map_err(to_err)?;
                if !p.username.is_empty() {
                    let pw = SecretServiceImpl.get(crate::config::SECRET_PROXY, &p.username).unwrap_or_default();
                    proxy = proxy.basic_auth(&p.username, &pw);
                }
                let bypass = p.bypass.replace([' ', ';'], ",");
                proxy = proxy.no_proxy(reqwest::NoProxy::from_string(&bypass));
                builder.proxy(proxy)
            }
        };

        let user_agent = if settings.user_agent.trim().is_empty() {
            DEFAULT_USER_AGENT.to_string()
        } else {
            settings.user_agent.trim().to_string()
        };
        let logins = settings
            .site_logins
            .iter()
            .filter(|l| !l.site.trim().is_empty())
            .map(|l| {
                let pw = SecretServiceImpl.get(crate::config::SECRET_SITE_LOGIN, &l.site).unwrap_or_default();
                (l.clone(), pw)
            })
            .collect();

        Ok(Self {
            client: builder.build().map_err(to_err)?,
            user_agent,
            logins: std::sync::Arc::new(logins),
            details: Default::default(),
        })
    }

    pub fn set_request_details(&self, details: RequestDetails) {
        *self.details.write() = details;
    }

    pub fn request_details(&self) -> RequestDetails {
        self.details.read().clone()
    }

    /// GET / HEAD with the user agent, the browser's Referer and cookies, and, if a saved
    /// login matches the host, sign-in.
    fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        let mut rb = self.client.request(method, url).header(USER_AGENT, &self.user_agent);
        {
            let d = self.details.read();
            if let Some(r) = d.referer.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                rb = rb.header(reqwest::header::REFERER, r);
            }
            if let Some(c) = d.cookies.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                rb = rb.header(reqwest::header::COOKIE, c);
            }
        }
        if let Some(host) = Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)) {
            if let Some((login, pw)) = self.logins.iter().find(|(l, _)| l.matches(&host)) {
                rb = rb.basic_auth(&login.username, Some(pw));
            }
        }
        rb
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, url)
    }

    fn head(&self, url: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::HEAD, url)
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn extract_filename_from_url(url_str: &str) -> String {
        if let Ok(parsed) = Url::parse(url_str) {
            if let Some(mut segments) = parsed.path_segments() {
                if let Some(last) = segments.next_back() {
                    let decoded = urlencoding::decode(last).unwrap_or_else(|_| last.into());
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        return trimmed.to_string();
                    }
                }
            }
        }
        "download.dat".to_string()
    }

    /// The file name in a Content-Disposition header. `;` and `=` inside quotes belong to the
    /// name, and `filename*` (which can carry any language) wins over `filename`.
    fn extract_filename_from_disposition(disposition: &str) -> Option<String> {
        let (mut plain, mut extended) = (None, None);
        for part in Self::header_parts(disposition) {
            let Some((key, value)) = part.split_once('=') else { continue };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "filename" => {
                    let name = match value.strip_prefix('"') {
                        Some(quoted) => unescape_quoted(quoted),
                        None => value.trim_matches('\'').to_string(),
                    };
                    // Many servers percent-encode the plain name too, and browsers decode it.
                    plain = Some(urlencoding::decode(&name).map(|s| s.into_owned()).unwrap_or(name));
                }
                "filename*" => {
                    let value = value.trim_matches('"');
                    let mut pieces = value.splitn(3, '\'');
                    extended = match (pieces.next(), pieces.next(), pieces.next()) {
                        (Some(charset), Some(_language), Some(encoded)) => {
                            let bytes = urlencoding::decode_binary(encoded.as_bytes());
                            Some(if charset.eq_ignore_ascii_case("iso-8859-1") {
                                bytes.iter().map(|b| *b as char).collect()
                            } else {
                                String::from_utf8_lossy(&bytes).into_owned()
                            })
                        }
                        _ => Some(value.to_string()),
                    };
                }
                _ => {}
            }
        }
        [extended, plain].into_iter().flatten().map(|n| n.trim().to_string()).find(|n| !n.is_empty())
    }

    /// Splits a header at the semicolons that aren't inside quotes.
    fn header_parts(header: &str) -> Vec<&str> {
        let (mut parts, mut start, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
        for (i, c) in header.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                ';' if !quoted => {
                    parts.push(&header[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        parts.push(&header[start..]);
        parts
    }

    /// A web page's HTML (its first 8 MB) and the address it really came from.
    pub async fn fetch_page(&self, url: &str) -> Result<(String, String)> {
        const MAX_PAGE: usize = 8 * 1024 * 1024;
        let failed = |e: reqwest::Error| IdmException::Network(NetworkException::ConnectionFailed(e.to_string()));
        let mut resp = self.get(url).send().await.map_err(failed)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(IdmException::Network(NetworkException::HttpStatus {
                code: status.as_u16(),
                message: status.canonical_reason().unwrap_or("").to_string(),
            }));
        }
        let address = resp.url().to_string();
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(failed)? {
            body.extend_from_slice(&chunk);
            if body.len() >= MAX_PAGE {
                break;
            }
        }
        Ok((address, String::from_utf8_lossy(&body).into_owned()))
    }

    /// GET a small document (e.g. a playlist) as text; 4xx/5xx are errors.
    pub async fn fetch_text(&self, url: &str) -> Result<String> {
        let bytes = self.fetch_bytes(url).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// GET a whole response body (e.g. one stream segment); 4xx/5xx are errors.
    pub async fn fetch_bytes(&self, url: &str) -> Result<Bytes> {
        let resp = self
            .get(url)
            .send()
            .await
            .map_err(|e| IdmException::Network(NetworkException::ConnectionFailed(e.to_string())))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(IdmException::Network(NetworkException::HttpStatus {
                code: status.as_u16(),
                message: status.canonical_reason().unwrap_or("").to_string(),
            }));
        }
        resp.bytes()
            .await
            .map_err(|e| IdmException::Network(NetworkException::TransferInterrupted(e.to_string())))
    }

    /// Size, ranges and name of the file at `url`. A site that refuses the link (401/403)
    /// is asked once more with its own address as the Referer (what most hotlink checks
    /// want); a web page where a file was expected is reported instead of being saved.
    pub async fn probe(&self, url: &str) -> Result<RemoteCapabilities> {
        let mut res = self.probe_once(url).await;
        let refused = matches!(&res, Err(IdmException::Network(NetworkException::HttpStatus { code: 401 | 403, .. })));
        if refused && self.details.read().referer.is_none() {
            if let Some(origin) = Url::parse(url).ok().map(|u| format!("{}/", u.origin().ascii_serialization())) {
                info!("Refused without a Referer; trying again with {}", origin);
                self.details.write().referer = Some(origin);
                res = self.probe_once(url).await;
                if res.is_err() {
                    self.details.write().referer = None;
                }
            }
        }
        match res {
            Ok(caps) if is_web_page(caps.content_type.as_deref()) && expects_file(url) => Err(IdmException::Network(NetworkException::NotAFile(
                "the link has probably expired, or the site wants you to open its page first. Download it again from the browser (with the extension), or fill in the page the link came from".into(),
            ))),
            Err(IdmException::Network(NetworkException::HttpStatus { code: code @ (401 | 403 | 410), message })) => {
                Err(IdmException::Network(NetworkException::HttpStatus {
                    code,
                    message: format!(
                        "{} (the link may have expired or only works from the page it came from; download it again from the browser with the extension)",
                        message
                    ),
                }))
            }
            other => other,
        }
    }

    async fn probe_once(&self, url: &str) -> Result<RemoteCapabilities> {
        info!("Probing capabilities for URL: {}", url);

        let headers = HeaderMap::new();

        // 1. Try HEAD request
        let head_res = self
            .head(url)
            .headers(headers.clone())
            .send()
            .await;

        match head_res {
            Ok(resp) if resp.status().is_success() => {
                let final_url = resp.url().to_string();
                let headers_ref = resp.headers();

                let content_length = headers_ref
                    .get(CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok());

                let accepts_ranges = headers_ref
                    .get(ACCEPT_RANGES)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.to_lowercase() == "bytes")
                    .unwrap_or(false);

                let etag = headers_ref
                    .get(ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.to_string());

                let last_modified = headers_ref
                    .get(LAST_MODIFIED)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.to_string());

                let content_type = headers_ref
                    .get(CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.to_string());

                let suggested_filename = headers_ref
                    .get(CONTENT_DISPOSITION)
                    .map(|v| String::from_utf8_lossy(v.as_bytes()))
                    .and_then(|v| Self::extract_filename_from_disposition(&v))
                    .or_else(|| Some(Self::extract_filename_from_url(&final_url)));

                let range_verified = if !accepts_ranges && content_length.is_some() {
                    self.verify_range_support(url).await
                } else {
                    accepts_ranges
                };

                let is_resumable = range_verified && (etag.is_some() || last_modified.is_some() || content_length.is_some());

                debug!("Probe succeeded via HEAD: len={:?}, ranges={}", content_length, range_verified);

                return Ok(RemoteCapabilities {
                    content_length,
                    accepts_ranges: range_verified,
                    etag,
                    last_modified,
                    content_type,
                    suggested_filename,
                    final_url,
                    is_resumable,
                });
            }
            _ => {}
        }

        // 2. Fallback to GET range=0-0 probe
        debug!("HEAD probe failed/unsupported; executing GET byte-range probe");
        let range_probe = self
            .get(url)
            .headers(headers)
            .header(RANGE, "bytes=0-0")
            .send()
            .await
            .map_err(|e| IdmException::Network(NetworkException::ConnectionFailed(e.to_string())))?;

        let final_url = range_probe.url().to_string();
        let status = range_probe.status();
        // A missing or failing address is an error, not a file of unknown size
        // (416 is what an empty file answers to bytes=0-0).
        if (status.is_client_error() || status.is_server_error()) && status != reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(IdmException::Network(NetworkException::HttpStatus {
                code: status.as_u16(),
                message: status.canonical_reason().unwrap_or("").to_string(),
            }));
        }
        let headers_ref = range_probe.headers();

        let accepts_ranges = status == reqwest::StatusCode::PARTIAL_CONTENT;

        let content_length = if accepts_ranges {
            headers_ref
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split('/').nth(1))
                .and_then(|v| v.parse::<u64>().ok())
        } else {
            headers_ref
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
        };

        let etag = headers_ref
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string());

        let last_modified = headers_ref
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string());

        let content_type = headers_ref
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string());

        let suggested_filename = headers_ref
            .get(CONTENT_DISPOSITION)
            .map(|v| String::from_utf8_lossy(v.as_bytes()))
            .and_then(|v| Self::extract_filename_from_disposition(&v))
            .or_else(|| Some(Self::extract_filename_from_url(&final_url)));

        Ok(RemoteCapabilities {
            content_length,
            accepts_ranges,
            etag,
            last_modified,
            content_type,
            suggested_filename,
            final_url,
            is_resumable: accepts_ranges,
        })
    }

    async fn verify_range_support(&self, url: &str) -> bool {
        // (also sends the Referer / cookies through self.get)
        let res = self
            .get(url)
            .header(RANGE, "bytes=0-0")
            .send()
            .await;

        match res {
            Ok(resp) => resp.status() == reqwest::StatusCode::PARTIAL_CONTENT,
            Err(_) => false,
        }
    }

    pub async fn stream_range(
        &self,
        url: &str,
        start: u64,
        end: u64,
        expected_total: u64,
    ) -> Result<impl Stream<Item = Result<Bytes>>> {
        let range_header = format!("bytes={}-{}", start, end);
        let resp = self
            .get(url)
            .header(RANGE, range_header)
            .send()
            .await
            .map_err(|e| IdmException::Network(NetworkException::ConnectionFailed(e.to_string())))?;

        // A ranged write is only safe when the server answers 206 with exactly the bytes
        // we asked for. A 200 means it ignored Range and is sending the whole file.
        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(http_error_or(resp.status(), || {
                IdmException::Network(NetworkException::RangeNotSupported(format!(
                    "server answered {} to a range request",
                    resp.status()
                )))
            }));
        }
        check_content_range(&resp, start, Some(end), Some(expected_total))?;

        let stream = resp.bytes_stream();
        Ok(futures::StreamExt::map(stream, |res| {
            res.map_err(|e| IdmException::Network(NetworkException::TransferInterrupted(e.to_string())))
        }))
    }

    pub async fn stream_full(
        &self,
        url: &str,
        resume_offset: u64,
        expected_total: Option<u64>,
    ) -> Result<(Option<u64>, impl Stream<Item = Result<Bytes>>)> {
        let mut req = self.get(url);
        if resume_offset > 0 {
            req = req.header(RANGE, format!("bytes={}-", resume_offset));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| IdmException::Network(NetworkException::ConnectionFailed(e.to_string())))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(http_error_or(status, || {
                IdmException::Network(NetworkException::HttpStatus {
                    code: status.as_u16(),
                    message: status.canonical_reason().unwrap_or("").to_string(),
                })
            }));
        }
        if resume_offset > 0 {
            // 200 = the server ignored the resume offset; appending would corrupt the file.
            if status != reqwest::StatusCode::PARTIAL_CONTENT {
                return Err(IdmException::Network(NetworkException::RangeNotSupported(
                    "server ignored the resume offset".into(),
                )));
            }
            check_content_range(&resp, resume_offset, None, expected_total)?;
        }
        let content_len = resp.content_length();
        let stream = resp.bytes_stream();
        Ok((
            content_len,
            futures::StreamExt::map(stream, |res| {
                res.map_err(|e| IdmException::Network(NetworkException::TransferInterrupted(e.to_string())))
            }),
        ))
    }
}

/// Turns 4xx/5xx into an HttpStatus error; anything else uses `otherwise`.
fn http_error_or(status: reqwest::StatusCode, otherwise: impl FnOnce() -> IdmException) -> IdmException {
    if status.is_client_error() || status.is_server_error() {
        IdmException::Network(NetworkException::HttpStatus {
            code: status.as_u16(),
            message: status.canonical_reason().unwrap_or("").to_string(),
        })
    } else {
        otherwise()
    }
}

/// Checks `Content-Range: bytes <start>-<end>/<total>` against what was requested.
/// `end` = None accepts any end (open-ended resume request).
/// When `expected_total` is set, a numeric `/total` must match the probed size.
fn check_content_range(
    resp: &reqwest::Response,
    start: u64,
    end: Option<u64>,
    expected_total: Option<u64>,
) -> Result<()> {
    let header = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    match content_range_ok(&header, start, end, expected_total) {
        Ok(()) => Ok(()),
        Err(expected) => Err(IdmException::Network(NetworkException::InvalidContentRange {
            expected,
            received: if header.is_empty() { "(none)".into() } else { header },
        })),
    }
}

/// `Ok(())` when the header matches the requested range (and total, if known).
pub(crate) fn content_range_ok(
    header: &str,
    start: u64,
    end: Option<u64>,
    expected_total: Option<u64>,
) -> std::result::Result<(), String> {
    let parsed = parse_content_range(header).ok_or_else(|| match end {
        Some(e) => format!("bytes {}-{}/{}", start, e, expected_total.map(|t| t.to_string()).unwrap_or_else(|| "*".into())),
        None => format!("bytes {}-", start),
    })?;
    if parsed.start != start {
        return Err(format!("bytes {}-", start));
    }
    if let Some(want_end) = end {
        if parsed.end != want_end {
            return Err(format!("bytes {}-{}", start, want_end));
        }
    }
    if let (Some(want), Some(got)) = (expected_total, parsed.total) {
        if got != want {
            return Err(format!("total {}", want));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: Option<u64>,
}

/// "bytes 100-199/1000" -> Some(ContentRange { start: 100, end: 199, total: Some(1000) }).
pub(crate) fn parse_content_range(v: &str) -> Option<ContentRange> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total_part) = rest.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    let start = a.trim().parse().ok()?;
    let end = b.trim().parse().ok()?;
    let total = match total_part.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some(ContentRange { start, end, total })
}

#[cfg(test)]
mod range_tests {
    use super::{content_range_ok, parse_content_range, ContentRange};

    #[test]
    fn parses_content_range() {
        assert_eq!(
            parse_content_range("bytes 100-199/1000"),
            Some(ContentRange { start: 100, end: 199, total: Some(1000) })
        );
        assert_eq!(
            parse_content_range("bytes 0-0/*"),
            Some(ContentRange { start: 0, end: 0, total: None })
        );
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range(""), None);
    }

    #[test]
    fn rejects_content_range_total_mismatch() {
        assert!(content_range_ok("bytes 0-99/100", 0, Some(99), Some(100)).is_ok());
        assert!(content_range_ok("bytes 0-99/200", 0, Some(99), Some(100)).is_err());
        assert!(content_range_ok("bytes 50-99/*", 50, Some(99), Some(100)).is_ok());
        assert!(content_range_ok("bytes 50-99/100", 50, None, Some(100)).is_ok());
        assert!(content_range_ok("bytes 0-99/100", 0, Some(99), None).is_ok());
    }
}

impl NetworkServiceTrait for NetworkServiceImpl {
    fn probe<'a>(&'a self, url: &'a str) -> Pin<Box<dyn Future<Output = Result<RemoteCapabilities>> + Send + 'a>> {
        Box::pin(self.probe(url))
    }
}

/// An HTML page rather than a file.
pub(crate) fn is_web_page(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|t| {
        let t = t.trim().to_ascii_lowercase();
        t.starts_with("text/html") || t.starts_with("application/xhtml")
    })
}

/// The address names a file (e.g. .rar, .zip, .exe), not a page or a script.
fn expects_file(url: &str) -> bool {
    let name = NetworkServiceImpl::extract_filename_from_url(url).to_ascii_lowercase();
    match name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() && ext.len() <= 5 => {
            !["htm", "html", "xhtml", "php", "asp", "aspx", "jsp", "cgi", "pl", "py", "do", "action", "dat"].contains(&ext)
        }
        _ => false,
    }
}

#[cfg(test)]
mod web_page_tests {
    use super::{expects_file, is_web_page};

    #[test]
    fn spots_web_pages_where_files_were_expected() {
        assert!(is_web_page(Some("text/html; charset=utf-8")));
        assert!(!is_web_page(Some("application/x-rar-compressed")));
        assert!(expects_file("https://files.example/pack/setup.rar?md5=abc&expires=1"));
        assert!(!expects_file("https://files.example/download.php?id=1"));
        assert!(!expects_file("https://files.example/get/12345"));
    }
}

#[cfg(test)]
mod referer_tests {
    use super::*;

    #[test]
    fn gives_helper_programs_the_same_proxy() {
        use crate::constants::ProxyMode;
        let with = |mode, host: &str| {
            let mut s = crate::config::Settings::default();
            s.proxy.mode = mode;
            s.proxy.host = host.into();
            s.proxy.port = 1080;
            NetworkServiceImpl::proxy_address(&s)
        };
        assert_eq!(with(ProxyMode::System, "x"), Ok(None));
        assert_eq!(with(ProxyMode::None, "x"), Ok(Some(String::new())));
        assert_eq!(with(ProxyMode::Http, " proxy.example "), Ok(Some("http://proxy.example:1080".into())));
        assert_eq!(with(ProxyMode::Socks5, "proxy.example"), Ok(Some("socks5h://proxy.example:1080".into())));
        assert!(with(ProxyMode::Http, "").is_err());
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A host with hotlink protection: 403 without a Referer from its own site.
    async fn protected_server() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                    let ok = req.lines().any(|l| l.starts_with("referer: http://127.0.0.1"));
                    let resp = if ok {
                        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\nhello"
                    } else {
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    };
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{}/pack/file.rar?md5=x&expires=1", addr)
    }

    #[tokio::test]
    async fn retries_with_the_site_as_referer() {
        let url = protected_server().await;
        let net = NetworkServiceImpl::with_settings(&crate::config::Settings::default()).unwrap();
        let caps = net.probe(&url).await.expect("second try with a Referer works");
        assert_eq!(caps.content_length, Some(5));
        assert!(net.request_details().referer.unwrap().starts_with("http://127.0.0.1"));
    }
}

/// Finds the router's internet connection service over UPnP: (control URL, service type).
pub fn upnp_find() -> std::result::Result<(String, String), String> {
    use std::net::UdpSocket;
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_secs(3))).map_err(|e| e.to_string())?;
    for st in ["urn:schemas-upnp-org:service:WANIPConnection:1", "urn:schemas-upnp-org:service:WANPPPConnection:1"] {
        let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {}\r\n\r\n", st);
        sock.send_to(msg.as_bytes(), "239.255.255.250:1900").map_err(|e| e.to_string())?;
        let mut buf = [0u8; 2048];
        while let Ok((n, _)) = sock.recv_from(&mut buf) {
            let reply = String::from_utf8_lossy(&buf[..n]).to_string();
            let Some(loc) = reply.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("location")).map(|(_, v)| v.trim().to_string())) else { continue };
            let Ok(desc) = http_plain("GET", &loc, None, None) else { continue };
            // <serviceType>st</serviceType> ... <controlURL>/x</controlURL>
            if let Some(i) = desc.find(st) {
                let rest = &desc[i..];
                if let Some(c) = rest.find("<controlURL>").and_then(|a| rest[a + 12..].find("</controlURL>").map(|b| rest[a + 12..a + 12 + b].to_string())) {
                    let base = Url::parse(&loc).map_err(|e| e.to_string())?;
                    let control = base.join(c.trim()).map_err(|e| e.to_string())?.to_string();
                    return Ok((control, st.to_string()));
                }
            }
        }
    }
    Err("no UPnP router answered (turn on UPnP in the router)".into())
}

/// New IP through UPnP: ForceTermination, then RequestConnection.
pub fn upnp_reconnect() -> std::result::Result<(), String> {
    let (control, st) = upnp_find()?;
    for action in ["ForceTermination", "RequestConnection"] {
        let body = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{a} xmlns:u=\"{st}\"/></s:Body></s:Envelope>",
            a = action,
            st = st
        );
        let _ = http_plain("POST", &control, Some(&format!("\"{}#{}\"", st, action)), Some(&body));
        std::thread::sleep(Duration::from_secs(if action == "ForceTermination" { 3 } else { 1 }));
    }
    Ok(())
}

/// Tiny HTTP/1.0 client for the router (plain http on the local network only).
fn http_plain(method: &str, url: &str, soap_action: Option<&str>, body: Option<&str>) -> std::result::Result<String, String> {
    use std::io::{Read, Write};
    let u = Url::parse(url).map_err(|e| e.to_string())?;
    if u.scheme() != "http" {
        return Err("router address isn't http".into());
    }
    let host = u.host_str().ok_or("no host")?;
    let port = u.port().unwrap_or(80);
    let mut s = std::net::TcpStream::connect((host, port)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let path = &url[u.origin().ascii_serialization().len()..];
    let body = body.unwrap_or("");
    let mut req = format!("{} {} HTTP/1.0\r\nHost: {}:{}\r\nContent-Length: {}\r\n", method, if path.is_empty() { "/" } else { path }, host, port, body.len());
    if let Some(a) = soap_action {
        req.push_str(&format!("Content-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: {}\r\n", a));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::new();
    let _ = s.take(1 << 20).read_to_string(&mut out);
    Ok(out)
}

/// The text up to the closing quote, with `\"` and `\\` turned back into the character.
fn unescape_quoted(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' if matches!(chars.peek(), Some('"' | '\\')) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod disposition_tests {
    use super::*;

    fn name(header: &str) -> Option<String> {
        NetworkServiceImpl::extract_filename_from_disposition(header)
    }

    #[test]
    fn reads_the_name_servers_send() {
        for (header, expected) in [
            ("attachment; filename=plain.zip", "plain.zip"),
            (r#"attachment; filename="report; final=1.zip""#, "report; final=1.zip"),
            (r#"attachment; filename="a \"b\".zip"; size=3"#, r#"a "b".zip"#),
            (r#"attachment; filename="C:\dir\file.zip""#, r"C:\dir\file.zip"),
            ("attachment; filename=\"old.zip\"; filename*=UTF-8''n%C3%A4me%20%3D1.zip", "n\u{e4}me =1.zip"),
            ("attachment; FileName*=utf-8'en'x.zip; filename=old.zip", "x.zip"),
            ("attachment; filename*=ISO-8859-1''caf%E9.pdf", "caf\u{e9}.pdf"),
            ("attachment; filename*=x.zip", "x.zip"),
            (r#"attachment; filename="my%20file.zip""#, "my file.zip"),
            (r#"attachment; filename="100% real.zip""#, "100% real.zip"),
            ("attachment; filename=\"\u{65e5}\u{672c}.zip\"", "\u{65e5}\u{672c}.zip"),
            ("attachment; filename='single.zip'", "single.zip"),
            (r#"attachment; filename*=UTF-8''; filename="kept.zip""#, "kept.zip"),
        ] {
            assert_eq!(name(header).as_deref(), Some(expected), "{header}");
        }
        for header in ["attachment", "inline; size=3", r#"attachment; filename="""#, ""] {
            assert_eq!(name(header), None, "{header}");
        }
    }
}
