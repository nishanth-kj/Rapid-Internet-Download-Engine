use crate::services::ReleaseInfo;

/// Checks the project's published releases for a newer version.
pub trait UpdateServiceTrait: Send + Sync {
    /// Reads the JSON list of releases and returns the highest version if it is above
    /// `current`. Drafts and tags that aren't version numbers (e.g. dependency uploads) are
    /// ignored; pre-releases count.
    fn newer_release(&self, current: &str, releases_json: &str) -> Option<ReleaseInfo>;
}
