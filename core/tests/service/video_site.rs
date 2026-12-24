//! Video downloads end to end, with a fake yt-dlp instead of the network.
use crate::support::*;
use idm_lib::config::LinkGrabberSettings;
use idm_lib::constants::LinkState;
use idm_lib::model::{DownloadItem, DownloadStatus};
use idm_lib::services::{LinkGrabberServiceImpl, VideoSiteServiceImpl};
use std::path::Path;
use std::time::Duration;

const PAGE: &str = "https://www.youtube.com/watch?v=";

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| !n.starts_with("test.db")).collect();
    names.sort();
    names
}

#[tokio::test]
async fn saves_under_the_title_and_remembers_it_after_a_restart() {
    install_yt_dlp();
    let dir = folder();
    let id = {
        let q = queue(&dir);
        let id = q.add_download(&format!("{PAGE}normal"), None, true).await.unwrap();
        let s = until_status(&q, id, DownloadStatus::Completed).await;
        assert_eq!(s.filename, "A title [id].mp4");
        assert_eq!((s.downloaded_bytes, s.total_bytes), (15, 15), "the finished file's size");
        assert_eq!(std::fs::read_to_string(&s.destination).unwrap(), "video and audio");
        tokio::time::sleep(Duration::from_millis(300)).await;
        id
    };
    assert_eq!(snapshot(&queue(&dir), id).filename, "A title [id].mp4");
}

#[tokio::test]
async fn sends_the_chosen_options_to_yt_dlp() {
    install_yt_dlp();
    let dir = folder();
    let mut settings = idm_lib::config::Settings { download_dir: dir.to_string_lossy().into_owned(), ..Default::default() };
    settings.video_max_height = 720;
    settings.video_subtitles = "en, de".into();
    let q = open_queue(&dir, settings);
    let request = idm_lib::services::RequestDetails { referer: Some("https://site.example/p".into()), cookies: Some("a=1".into()) };
    let id = q.add_download_with(&format!("{PAGE}normal"), None, Some("100% mine.mp4".into()), true, request).await.unwrap();
    let s = until_status(&q, id, DownloadStatus::Completed).await;
    assert_eq!(s.filename, "100% mine.mp4", "a chosen name is kept");
    let args = std::fs::read_to_string(dir.join("100% mine.args")).unwrap();
    for wanted in ["bv*[height<=720]+ba/b[height<=720]", "--merge-output-format\nmp4", "--sub-langs\nen,de", "--referer\nhttps://site.example/p", "--add-header\nCookie:a=1", "--no-playlist"] {
        assert!(args.contains(wanted), "{wanted} in {args}");
    }
}

#[tokio::test]
async fn shows_the_sites_reason_when_it_fails() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let id = q.add_download(&format!("{PAGE}private"), None, true).await.unwrap();
    let s = until_status(&q, id, DownloadStatus::Error).await;
    assert!(s.error_message.unwrap().contains("Video unavailable"));
    assert_eq!(s.filename, "video.mp4");
    let id = q.add_download(&format!("{PAGE}nofile"), None, true).await.unwrap();
    assert!(until_status(&q, id, DownloadStatus::Error).await.error_message.unwrap().contains("no file was saved"));
}

#[tokio::test]
async fn a_video_that_does_not_fit_stops_at_once_with_a_clear_reason() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let id = q.add_download(&format!("{PAGE}huge"), None, true).await.unwrap();
    let s = until_status(&q, id, DownloadStatus::Error).await;
    assert!(s.error_message.unwrap().contains("Insufficient disk space"));
}

#[tokio::test]
async fn pausing_ends_every_yt_dlp_process_and_removing_deletes_its_parts() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    std::fs::write(dir.join("Clip.txt"), "mine").unwrap();
    let id = q.add_download_as(&format!("{PAGE}slow"), None, Some("Clip.mp4".into()), true).await.unwrap();
    let alive = dir.join("Clip.alive");
    until("yt-dlp's second process", || alive.is_file()).await;
    q.pause_download(id);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = std::fs::read_to_string(&alive).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(std::fs::read_to_string(&alive).unwrap(), before, "still running after pause");
    assert_eq!(snapshot(&q, id).status, DownloadStatus::Paused);

    q.delete_download(id, false);
    until("the parts to go", || !dir.join("Clip.f137.mp4").exists()).await;
    assert!(files(&dir).contains(&"Clip.txt".to_string()), "other files stay");
}

#[tokio::test]
async fn resuming_right_after_pausing_starts_again() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let id = q.add_download_as(&format!("{PAGE}slow"), None, Some("Clip.mp4".into()), true).await.unwrap();
    let alive = dir.join("Clip.alive");
    until("the first run", || alive.is_file()).await;
    q.pause_download(id);
    q.resume_download(id);
    tokio::time::sleep(Duration::from_secs(1)).await;
    std::fs::remove_file(&alive).ok();
    until("the second run", || alive.is_file()).await;
    assert_eq!(snapshot(&q, id).status, DownloadStatus::Downloading);
    // Paused again while the old run is still stopping: it must stay paused.
    q.pause_download(id);
    q.resume_download(id);
    q.pause_download(id);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(snapshot(&q, id).status, DownloadStatus::Paused);
    q.delete_download(id, true);
}

#[tokio::test]
async fn an_error_saved_as_a_name_is_repaired() {
    let dir = folder();
    let now = 1;
    let mut conn = idm_lib::utils::connect_sqlite(&dir.join("test.db")).unwrap();
    idm_lib::model::database::init_schema(&mut conn).unwrap();
    let name = "yt-dlp isn't installed (Options › Link grabber › Get yt-dlp)";
    let item = DownloadItem { download_id: 0, url: format!("{PAGE}x"), destination: dir.join(name).to_string_lossy().into_owned(), filename: name.into(), total_bytes: 0, downloaded_bytes: 0,
        status: DownloadStatus::Paused, mime_type: None, checksum: None, created_at: now, updated_at: now };
    let id = item.insert(&mut conn).unwrap();
    drop(conn);
    let s = snapshot(&queue(&dir), id);
    assert_eq!(s.filename, "video.mp4");
    assert_eq!(Path::new(&s.destination), dir.join("video.mp4"));
}

#[tokio::test]
async fn the_link_grabber_lists_videos_and_keeps_errors_out_of_names() {
    install_yt_dlp();
    let rules = LinkGrabberSettings::default();
    let rows = LinkGrabberServiceImpl.check(vec![format!("{PAGE}a&list=PL1"), format!("{PAGE}private")], &rules).await;
    let names: Vec<_> = rows.iter().map(|r| (r.filename.as_str(), r.state)).collect();
    assert_eq!(names, [("One_ a _ b.mp4", LinkState::Online), ("Two.mp4", LinkState::Online), ("video.mp4", LinkState::Offline)]);
    assert_eq!(rows[1].package, "My list");
    assert!(rows[2].error.as_deref().unwrap().contains("Video unavailable"));
    assert!(VideoSiteServiceImpl.expand(&format!("{PAGE}private")).await.unwrap_err().starts_with("[youtube]"));
}
