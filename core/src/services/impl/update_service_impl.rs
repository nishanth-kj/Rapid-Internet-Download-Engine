use crate::exception::{IdmException, NetworkException, Result};
use crate::services::{NetworkServiceImpl, UpdateServiceTrait};

/// The project's published releases, newest first. (Not `/releases/latest`: that leaves out
/// pre-releases, and every 0.x version is one, so it never finds anything.)
const RELEASES_URL: &str = "https://api.github.com/repos/nishanth-kj/Rapid-Internet-Download-Engine/releases?per_page=50";

/// A published release that is newer than the running app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// e.g. "0.2.0"
    pub version: String,
    /// Release page to open in the browser.
    pub url: String,
}

pub struct UpdateServiceImpl;

/// "v1.2.3" / "1.2" -> [1, 2, 3] / [1, 2, 0]; None if it isn't a version number.
fn version_parts(text: &str) -> Option<[u64; 3]> {
    let t = text.trim().trim_start_matches(['v', 'V']);
    let mut out = [0u64; 3];
    let mut n = 0;
    for part in t.split('.') {
        if n == 3 {
            return None;
        }
        out[n] = part.parse().ok()?;
        n += 1;
    }
    (n > 0).then_some(out)
}

impl UpdateServiceTrait for UpdateServiceImpl {
    fn newer_release(&self, current: &str, releases_json: &str) -> Option<ReleaseInfo> {
        let v: serde_json::Value = serde_json::from_str(releases_json).ok()?;
        // Other tags (build dependencies) aren't version numbers and are skipped.
        let (latest, v) = v
            .as_array()?
            .iter()
            .filter(|r| r["draft"].as_bool() != Some(true))
            .filter_map(|r| Some((version_parts(r["tag_name"].as_str()?)?, r)))
            .max_by_key(|(version, _)| *version)?;
        let tag = v["tag_name"].as_str()?;
        if latest <= version_parts(current)? {
            return None;
        }
        let url = v["html_url"].as_str().unwrap_or("https://github.com/nishanth-kj/Rapid-Internet-Download-Engine/releases").to_string();
        Some(ReleaseInfo { version: tag.trim_start_matches(['v', 'V']).to_string(), url })
    }
}

impl UpdateServiceImpl {
    /// Asks the release server; Ok(None) when this is the newest version.
    pub async fn check(&self) -> Result<Option<ReleaseInfo>> {
        match NetworkServiceImpl::new()?.fetch_text(RELEASES_URL).await {
            Ok(json) => Ok(self.newer_release(crate::config::APP_VERSION, &json)),
            // No release published yet.
            Err(IdmException::Network(NetworkException::HttpStatus { code: 404, .. })) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(tag: &str) -> String {
        format!(r#"[{{"tag_name":"{tag}","html_url":"https://example.com/r/{tag}","draft":false,"prerelease":false}}]"#)
    }

    #[test]
    fn finds_only_newer_versions() {
        let s = UpdateServiceImpl;
        assert_eq!(s.newer_release("0.1.0", &json("v0.2.0")).map(|r| r.version), Some("0.2.0".into()));
        assert_eq!(s.newer_release("0.1.0", &json("1.0")).map(|r| r.version), Some("1.0".into()));
        assert!(s.newer_release("0.2.0", &json("v0.2.0")).is_none());
        assert!(s.newer_release("1.0.0", &json("v0.9.9")).is_none());
        assert!(s.newer_release("0.1.0", &json("deps-libtorrent-2.1.1")).is_none());
        assert!(s.newer_release("0.1.0", "not json").is_none());
        assert!(s.newer_release("0.1.0", "[]").is_none());
    }

    #[test]
    fn picks_the_highest_version_from_the_list() {
        // The shape of the project's real list: pre-releases, and tags that aren't versions.
        let list = r#"[{"tag_name":"v0.9.0","draft":true},
            {"tag_name":"deps-libtorrent-2.1.1-ffmpeg-9.0.2","prerelease":true},
            {"tag_name":"v0.1.9","prerelease":true,"html_url":"https://example.com/9"},
            {"tag_name":"v0.1.10","prerelease":true,"html_url":"https://example.com/10"}]"#;
        let found = UpdateServiceImpl.newer_release("0.1.1", list).unwrap();
        assert_eq!((found.version.as_str(), found.url.as_str()), ("0.1.10", "https://example.com/10"));
        assert!(UpdateServiceImpl.newer_release("0.1.10", list).is_none());
    }
}
