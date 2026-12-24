use crate::constants::SearchCategory;
use crate::services::{SearchPlugin, SearchResult};

/// Torrent search through plugins: small JSON files that describe a site's search address
/// and how to read its answer. They run in Rust; none are built in.
pub trait SearchServiceTrait: Send + Sync {
    /// Reads and checks a plugin file. Err explains what is wrong.
    fn parse_plugin(&self, id: &str, json: &str) -> Result<SearchPlugin, String>;
    /// The address to fetch for a query (None if the plugin lacks the category).
    fn search_url(&self, plugin: &SearchPlugin, query: &str, category: SearchCategory) -> Option<String>;
    /// Results from one answer of the site.
    fn parse_results(&self, plugin: &SearchPlugin, body: &str, query: &str) -> Vec<SearchResult>;
}
