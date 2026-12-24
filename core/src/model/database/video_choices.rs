use crate::constants::{VideoChoice, VideoFormat, VideoQuality};
use crate::exception::Result;
use crate::model::database::db_err;
use crate::model::database::downloads::{downloads, DownloadId};
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sqlite::{Sqlite, SqliteConnection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

diesel::table! {
    video_choices (video_choice_id) {
        video_choice_id -> BigInt,
        download_id -> BigInt,
        format -> Integer,
        max_height -> Integer,
    }
}

diesel::joinable!(video_choices -> downloads (download_id));
diesel::allow_tables_to_appear_in_same_query!(video_choices, downloads);

/// One row of the `video_choices` table: the format and quality picked for one video.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Queryable, Selectable, Insertable)]
#[diesel(table_name = video_choices, check_for_backend(Sqlite))]
pub struct VideoChoiceItem {
    /// Assigned by SQLite on insert.
    #[diesel(skip_insertion)]
    pub video_choice_id: i64,
    pub download_id: DownloadId,
    /// `VideoFormat` code.
    pub format: i32,
    /// 0 = the best there is.
    pub max_height: i32,
}

impl VideoChoiceItem {
    /// Diesel can't create tables, so this one statement is SQL.
    const CREATE_TABLE_SQL: &'static str = "
        CREATE TABLE IF NOT EXISTS video_choices (
            video_choice_id INTEGER PRIMARY KEY AUTOINCREMENT,
            download_id INTEGER NOT NULL UNIQUE REFERENCES downloads (download_id) ON DELETE CASCADE,
            format INTEGER NOT NULL,
            max_height INTEGER NOT NULL
        );
    ";

    pub fn create_table(conn: &mut SqliteConnection) -> Result<()> {
        conn.batch_execute(Self::CREATE_TABLE_SQL).map_err(|e| db_err("Failed to create video_choices table", e))
    }

    /// Saves (or replaces) the choice for one download.
    pub fn save(conn: &mut SqliteConnection, download_id: DownloadId, choice: VideoChoice) -> Result<()> {
        conn.transaction(|c| {
            diesel::delete(video_choices::table.filter(video_choices::download_id.eq(download_id))).execute(c)?;
            diesel::insert_into(video_choices::table)
                .values(Self { video_choice_id: 0, download_id, format: choice.format.to_i32(), max_height: choice.quality.0 as i32 })
                .execute(c)?;
            Ok(())
        })
        .map_err(|e| db_err("Failed to save the video choice", e))
    }

    pub fn all_by_download(conn: &mut SqliteConnection) -> Result<HashMap<DownloadId, VideoChoice>> {
        let rows: Vec<Self> = video_choices::table.select(Self::as_select()).load(conn).map_err(|e| db_err("Failed to read video choices", e))?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let format = VideoFormat::from_code(r.format).unwrap_or_default();
                (r.download_id, VideoChoice { format, quality: VideoQuality(r.max_height.max(0) as u32) })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::database::DownloadItem;

    #[test]
    fn saves_replaces_and_cascades() {
        let mut c = SqliteConnection::establish(":memory:").unwrap();
        c.batch_execute("PRAGMA foreign_keys = ON;").unwrap();
        DownloadItem::create_table(&mut c).unwrap();
        VideoChoiceItem::create_table(&mut c).unwrap();
        let id = DownloadItem::new("u".into(), "d".into(), "f".into()).insert(&mut c).unwrap();
        VideoChoiceItem::save(&mut c, id, VideoChoice::default()).unwrap();
        let mp3 = VideoChoice { format: VideoFormat::AudioMp3, quality: VideoQuality(720) };
        VideoChoiceItem::save(&mut c, id, mp3).unwrap();
        assert_eq!(VideoChoiceItem::all_by_download(&mut c).unwrap()[&id], mp3);
        DownloadItem::delete(&mut c, id).unwrap();
        assert!(VideoChoiceItem::all_by_download(&mut c).unwrap().is_empty());
    }
}
