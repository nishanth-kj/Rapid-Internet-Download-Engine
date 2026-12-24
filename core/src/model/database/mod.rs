pub mod categories;
pub mod comments;
pub mod downloads;
pub mod mirrors;
pub mod request_headers;
pub mod segments;
pub mod tags;
pub mod torrents;
pub mod video_choices;

use crate::exception::{DatabaseException, IdmException, Result};
use diesel::sqlite::SqliteConnection;

/// Creates any missing tables and upgrades ones made by earlier versions.
/// `downloads` comes first: the other tables point at it.
pub fn init_schema(conn: &mut SqliteConnection) -> Result<()> {
    DownloadItem::create_table(conn)?;
    TorrentItem::create_table(conn)?;
    SegmentItem::create_table(conn)?;
    TagItem::create_table(conn)?;
    MirrorItem::create_table(conn)?;
    RequestHeaderItem::create_table(conn)?;
    CommentItem::create_table(conn)?;
    CategoryItem::create_table(conn)?;
    VideoChoiceItem::create_table(conn)?;
    Ok(())
}

/// Wraps a Diesel error with what was being done.
pub(crate) fn db_err(context: &str, e: diesel::result::Error) -> IdmException {
    DatabaseException::Sqlite(format!("{}: {}", context, e)).into()
}

pub use crate::constants::DownloadStatus;
pub use categories::CategoryItem;
pub use comments::CommentItem;
pub use downloads::{DownloadId, DownloadItem};
pub use mirrors::MirrorItem;
pub use request_headers::RequestHeaderItem;
pub use segments::SegmentItem;
pub use tags::TagItem;
pub use torrents::TorrentItem;
pub use video_choices::VideoChoiceItem;
