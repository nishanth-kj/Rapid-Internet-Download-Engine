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

#[tokio::test]
async fn shows_the_title_and_the_whole_size_while_it_runs() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let id = q.add_download(&format!("{PAGE}slow"), None, true).await.unwrap();
    until("progress", || snapshot(&q, id).downloaded_bytes == 10).await;
    let s = snapshot(&q, id);
    assert_eq!((s.filename.as_str(), s.total_bytes), ("A title [id].mp4", 150), "picture and sound together");
    q.pause_download(id);
    tokio::time::sleep(Duration::from_millis(900)).await;
    // The title is remembered, so Resume finds the parts after a restart.
    assert_eq!(snapshot(&queue(&dir), id).filename, "A title [id].mp4");
    q.delete_download(id, true);
    until("the parts to go", || !dir.join("A title [id].f137.mp4").exists()).await;
}

#[tokio::test]
async fn the_same_video_again_is_really_downloaded_again() {
    install_yt_dlp();
    let dir = folder();
    std::fs::write(dir.join("A title [id].mp4"), "old").unwrap();
    let q = queue(&dir);
    let id = q.add_download(&format!("{PAGE}normal"), None, true).await.unwrap();
    assert_eq!(until_status(&q, id, DownloadStatus::Completed).await.filename, "A title [id] (2).mp4");
    assert_eq!(std::fs::read_to_string(dir.join("A title [id].mp4")).unwrap(), "old", "the first file stays");

    let settings = idm_lib::config::Settings { download_dir: dir.to_string_lossy().into_owned(), if_file_exists: idm_lib::constants::FileExistsAction::Overwrite, ..Default::default() };
    let dir2 = folder();
    let q = open_queue(&dir2, settings);
    let id = q.add_download(&format!("{PAGE}normal"), None, true).await.unwrap();
    assert_eq!(until_status(&q, id, DownloadStatus::Completed).await.filename, "A title [id].mp4");
    assert_eq!(std::fs::read_to_string(dir.join("A title [id].mp4")).unwrap(), "video and audio", "replaced once the new one was complete");
}

#[tokio::test]
async fn saving_the_sound_leaves_a_saved_video_alone() {
    install_yt_dlp();
    let dir = folder();
    let video = dir.join("A title [id].webm");
    std::fs::write(&video, "my video").unwrap();
    let settings = idm_lib::config::Settings { download_dir: dir.to_string_lossy().into_owned(), video_format: idm_lib::constants::VideoFormat::AudioMp3, ..Default::default() };
    let q = open_queue(&dir, settings);
    for name in ["A title [id].mp3", "A title [id] (2).mp3"] {
        let id = q.add_download(&format!("{PAGE}normal"), None, true).await.unwrap();
        assert_eq!(until_status(&q, id, DownloadStatus::Completed).await.filename, name);
        assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), "sound from the site");
    }
    assert_eq!(std::fs::read_to_string(&video).unwrap(), "my video");
    let left = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".webm")).count();
    assert_eq!(left, 1, "the working files are gone");
}

#[tokio::test]
async fn two_downloads_of_one_video_do_not_mix() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let first = q.add_download(&format!("{PAGE}slow"), None, true).await.unwrap();
    until("the first title", || snapshot(&q, first).filename == "A title [id].mp4").await;
    let second = q.add_download(&format!("{PAGE}normal"), None, true).await.unwrap();
    assert_eq!(until_status(&q, second, DownloadStatus::Completed).await.filename, "A title [id] (2).mp4");
    q.delete_download(first, true);
}

#[tokio::test]
async fn a_dropped_connection_is_tried_again() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let id = q.add_download(&format!("{PAGE}flaky"), None, true).await.unwrap();
    until_status(&q, id, DownloadStatus::Completed).await;
    assert!(dir.join("A title [id].tried").exists(), "the first run failed");
}

#[tokio::test]
async fn a_playlist_link_points_to_the_link_grabber() {
    install_yt_dlp();
    let dir = folder();
    let q = queue(&dir);
    let id = q.add_download("https://www.youtube.com/playlist?list=PL1", None, true).await.unwrap();
    let s = until_status(&q, id, DownloadStatus::Error).await;
    assert!(s.error_message.unwrap().contains("43 videos. Open it in the Link Grabber"));
}

/// Get FFmpeg for this system: `cargo test --test suite -- --ignored ffmpeg_live`.
#[tokio::test]
#[ignore = "needs the internet"]
async fn ffmpeg_live() {
    app_data();
    let ffmpeg = idm_lib::services::VideoSiteServiceImpl.fetch_ffmpeg().await.unwrap();
    let ffprobe = ffmpeg.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
    for program in [ffmpeg, ffprobe] {
        let out = std::process::Command::new(&program).arg("-version").output().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).starts_with("ff"), "{}", program.display());
    }
}

/// The real site and the real yt-dlp, which it downloads itself. On its own, because the other
/// tests put a fake one in the same place:
/// `cargo test --test suite -- --ignored youtube_live`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn youtube_live() {
    use idm_lib::constants::VideoFormat;
    let dir = folder();
    let probe = |file: &str| {
        let out = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0", file]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).split_whitespace().map(str::to_string).collect::<Vec<_>>()
    };
    for (link, format, ext, codecs) in [
        ("https://www.youtube.com/watch?v=jNQXAC9IVRw", VideoFormat::Mp4, "mp4", &["h264", "aac"][..]),
        ("https://youtu.be/jNQXAC9IVRw", VideoFormat::Webm, "webm", &["vp9", "opus"]),
        ("https://www.youtube.com/shorts/tPEE9ZwTmy0", VideoFormat::Mp4, "mp4", &["h264", "aac"]),
        ("https://www.youtube.com/watch?v=jNQXAC9IVRw", VideoFormat::AudioM4a, "m4a", &["aac"]),
        ("https://www.youtube.com/watch?v=jNQXAC9IVRw", VideoFormat::AudioMp3, "mp3", &["mp3"]),
    ] {
        let q = open_queue(&folder(), idm_lib::config::Settings { download_dir: dir.to_string_lossy().into_owned(), video_format: format, ..Default::default() });
        let id = q.add_download(link, None, true).await.unwrap();
        let (mut steps, started) = (std::collections::BTreeSet::new(), std::time::Instant::now());
        let s = loop {
            let s = snapshot(&q, id);
            steps.insert(s.downloaded_bytes);
            match s.status {
                DownloadStatus::Completed => break s,
                DownloadStatus::Error => panic!("{link}: {:?}", s.error_message),
                _ => assert!(started.elapsed() < Duration::from_secs(180), "{link}: took too long"),
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        println!("{link} -> {} ({} bytes, {} progress steps, {:?})", s.filename, s.total_bytes, steps.len(), started.elapsed());
        assert!(s.filename.ends_with(ext), "{}", s.filename);
        assert_eq!(probe(&s.destination), codecs, "{}", s.filename);
        assert!(steps.len() > 2, "progress is shown: {steps:?}");
    }
}

#[tokio::test]
async fn a_video_keeps_its_own_format_and_quality() {
    use idm_lib::constants::{VideoChoice, VideoFormat, VideoQuality};
    install_yt_dlp();
    let dir = folder();
    let request = idm_lib::services::RequestDetails::default;
    let mp3 = VideoChoice { format: VideoFormat::AudioMp3, quality: VideoQuality(0) };
    let small = VideoChoice { format: VideoFormat::Mkv, quality: VideoQuality(480) };
    {
        let q = queue(&dir);
        // Any address works, not only the known video sites.
        let id = q.add_video("https://player.example/normal", None, Some("Clip.mkv".into()), true, request(), small).await.unwrap();
        until_status(&q, id, DownloadStatus::Completed).await;
        let args = std::fs::read_to_string(dir.join("Clip.args")).unwrap();
        assert!(args.contains("height<=480") && args.contains("--merge-output-format\nmkv"), "{args}");
        q.add_video(&format!("{PAGE}normal"), None, Some("Song.mp3".into()), false, request(), mp3).await.unwrap();
    }
    // The choice is still known after a restart.
    let q = queue(&dir);
    let id = q.get_all_snapshots().into_iter().find(|s| s.filename == "Song.mp3").unwrap().id;
    q.resume_download(id);
    let args = dir.join(format!("Song.ride-{id}.args")); // the working name of a sound download
    until("the second run", || args.is_file()).await;
    assert!(std::fs::read_to_string(&args).unwrap().contains("--audio-format\nmp3"));
    q.delete_download(id, true);
}
