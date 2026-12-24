//! The Link Grabber against a small website on this computer.
use crate::support::*;
use idm_lib::config::{CrawlerRule, LinkGrabberSettings, PackagizerRule, ReplaceRule};
use idm_lib::constants::{CrawlAction, LinkState};
use idm_lib::services::{GrabbedLink, LinkGrabberServiceImpl};

async fn site() -> String {
    serve(|r| {
        let from_page = r.header("referer").is_some_and(|v| v.contains("/album"));
        match r.path.as_str() {
            "/album" => page(
                r#"<title>My / Album</title><a href="/files/one.zip">1</a><a href="/files/two.mp3">2</a><a href="/files/gone.pdf">3</a>
                <a href="/download?id=5">4</a><a href="/download/help">5</a><a href="/wiki/Photo.jpg">6</a><img src="/thumb.jpg">
                <iframe src="/player"></iframe><iframe src="/missing"></iframe><a href="magnet:?xt=urn:btih:abc&dn=Big+Movie">7</a>
                <a href="https://www.youtube.com/watch?v=embedded000">8</a>"#,
            ),
            "/player" => page(r#"<script>player({"hls":"\/live\/x", file:"HOST/live/master.m3u8"})</script><video src="/files/clip.mp4"></video>"#),
            "/empty" => page("<title>Nothing</title><p>text</p>"),
            "/files/one.zip" if !from_page => Reply("403 Forbidden", vec![], vec![]),
            "/files/one.zip" | "/files/two.mp3" | "/files/clip.mp4" | "/thumb.jpg" => file(b"12345"),
            "/download?id=5" => Reply("200 OK", vec!["Content-Type: application/zip".into(), "Content-Disposition: attachment; filename=\"report; final=1.zip\"".into()], b"123".to_vec()),
            "/download/help" | "/wiki/Photo.jpg" => page("a page about it"),
            _ => not_found(),
        }
    })
    .await
}

fn names(rows: &[GrabbedLink]) -> Vec<&str> {
    let mut n: Vec<&str> = rows.iter().map(|r| r.filename.as_str()).collect();
    n.sort();
    n
}

#[tokio::test]
async fn lists_everything_on_a_page() {
    install_yt_dlp();
    let site = site().await;
    let rows = LinkGrabberServiceImpl.check(vec![format!("{site}/album")], &LinkGrabberSettings::default()).await;
    assert_eq!(names(&rows), ["Big Movie", "One_ a _ b.mp4", "clip.mp4", "gone.pdf", "one.zip", "report; final=1.zip", "thumb.jpg", "two.mp3"], "pages that only look like files are left out");
    assert!(rows.iter().all(|r| r.package == "My _ Album"));
    let row = |name: &str| rows.iter().find(|r| r.filename == name).unwrap();
    assert_eq!((row("one.zip").state, row("one.zip").size), (LinkState::Online, Some(5)), "asked with the page as Referer");
    assert_eq!(row("gone.pdf").state, LinkState::Offline);
    assert!(row("gone.pdf").error.is_some());
    assert_eq!(row("clip.mp4").found_on.as_deref(), Some(format!("{site}/player").as_str()));
    let ticked = |n: &str| row(n).ticked_at_first();
    assert!(ticked("one.zip") && ticked("Big Movie") && !ticked("thumb.jpg") && !ticked("gone.pdf"));
}

#[tokio::test]
async fn explains_a_page_without_files_and_a_missing_page() {
    install_yt_dlp();
    let site = site().await;
    let rows = LinkGrabberServiceImpl.check(vec![format!("{site}/empty"), format!("{site}/nothing")], &LinkGrabberSettings::default()).await;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].error.as_deref().unwrap().contains("no files"));
    assert!(rows[1].error.as_deref().unwrap().contains("404"));
}

#[tokio::test]
async fn names_streams_like_videos() {
    let site = serve(|_| Reply("200 OK", vec!["Content-Type: application/vnd.apple.mpegurl".into()], b"#EXTM3U".to_vec())).await;
    let links = ["master.m3u8", "concert.m3u8", "clip.mpd"].map(|f| format!("{site}/{f}")).to_vec();
    let rows = LinkGrabberServiceImpl.check(links, &LinkGrabberSettings::default()).await;
    assert_eq!(rows.iter().map(|r| r.filename.as_str()).collect::<Vec<_>>(), ["video.ts", "concert.ts", "clip.mp4"]);
    assert!(rows.iter().all(|r| r.size.is_none()), "the playlist's size isn't the video's");
}

#[tokio::test]
async fn follows_the_rules_from_options() {
    let site = site().await;
    let rules = LinkGrabberSettings {
        link_filter: vec!["*.mp3".into()],
        packagizer: vec![PackagizerRule { pattern: "*.zip".into(), folder: "D:/Zips".into(), rename: "my-{name}.{ext}".into(), ..Default::default() }],
        url_rewrite: vec![ReplaceRule { pattern: "/old$".into(), replacement: "/album".into() }],
        crawler_rules: vec![CrawlerRule { pattern: "*/skip".into(), action: CrawlAction::Skip, ..Default::default() }],
        ..Default::default()
    };
    let rows = LinkGrabberServiceImpl.check(vec![format!("{site}/old"), format!("{site}/skip")], &rules).await;
    assert!(rows.iter().all(|r| !r.url.ends_with(".mp3")));
    let zip = rows.iter().find(|r| r.url.ends_with("one.zip")).unwrap();
    assert_eq!((zip.filename.as_str(), zip.folder.as_str(), zip.package.as_str()), ("my-one.zip", "D:/Zips", "My _ Album"));
    assert!(!rows.iter().any(|r| r.url.ends_with("/skip")));
}

/// The type buttons above the list: what is hidden is neither ticked nor downloaded.
#[test]
fn type_filter_limits_ticks_and_downloads() {
    use idm_lib::constants::LinkState;
    use idm_lib::services::GrabbedLink;
    use idm_lib::ui::app::LinkGrabberState;
    use idm_lib::ui::format::FileCategory;

    let link = |name: &str| GrabbedLink {
        url: format!("https://files.example/{name}"),
        filename: name.into(),
        size: None,
        host: "files.example".into(),
        state: LinkState::Online,
        package: "p".into(),
        folder: String::new(),
        error: None,
        found_on: None,
        video: None,
        best_height: 0,
    };
    let mut g = LinkGrabberState { rows: ["a.zip", "b.mp4", "c.mp4", "d.pdf"].map(|n| (link(n), true)).into(), ..Default::default() };
    assert_eq!(g.types(), [(FileCategory::Compressed, 1), (FileCategory::Documents, 1), (FileCategory::Video, 2)]);
    assert_eq!(g.picked(), 4);

    g.only = Some(FileCategory::Video);
    assert_eq!(g.picked(), 2);
    g.tick_shown(false);
    assert_eq!(g.picked(), 0);
    g.tick_shown(true);
    let names: Vec<String> = g.take_picked().into_iter().map(|l| l.filename).collect();
    assert_eq!(names, ["b.mp4", "c.mp4"]);

    // Nothing of that type is left, so everything shows again, still ticked.
    assert_eq!(g.only, None);
    assert_eq!(g.picked(), 2);
}

/// Format and quality per video, and one choice for all of them.
#[test]
fn each_video_can_be_saved_differently() {
    use idm_lib::constants::{VideoChoice, VideoFormat, VideoQuality};
    let mut link = GrabbedLink {
        url: "https://youtu.be/aqz-KE-bpKQ".into(),
        filename: "Song. Live.mp4".into(),
        size: None,
        host: "youtu.be".into(),
        state: LinkState::Online,
        package: "p".into(),
        folder: String::new(),
        error: None,
        found_on: None,
        video: Some(VideoChoice::default()),
        best_height: 1080,
    };
    link.choose(VideoChoice { format: VideoFormat::AudioMp3, quality: VideoQuality(720) });
    assert_eq!((link.filename.as_str(), link.category()), ("Song. Live.mp3", idm_lib::ui::format::FileCategory::Music));
    link.choose(VideoChoice { format: VideoFormat::Mkv, ..Default::default() });
    assert_eq!(link.filename, "Song. Live.mkv");
    let mut file = GrabbedLink { video: None, filename: "a.mp4".into(), ..link };
    file.choose(VideoChoice { format: VideoFormat::AudioMp3, ..Default::default() });
    assert_eq!((file.filename.as_str(), file.video), ("a.mp4", None), "an ordinary file has no choice");

    let offered = |best| VideoQuality::up_to(best).iter().map(|q| q.to_string()).collect::<Vec<_>>();
    assert_eq!(offered(720), ["Best quality", "720p", "480p", "360p", "240p", "144p"]);
    assert_eq!(offered(0).len(), 10);
}

/// Pictures, sound and video that don't name a file are named after what the server says.
#[tokio::test]
async fn finds_media_without_file_names() {
    app_data();
    let typed = |kind: &str| Reply("200 OK", vec![format!("Content-Type: {kind}")], b"12345".to_vec());
    let site = serve(move |r| match r.path.as_str() {
        "/gallery" => page(r#"<title>G</title><img src="/photo?id=5"><img src="/live/shot.jxl"><div style="background-image: url('/back.avif')"></div>
            <audio src="/song/7"></audio><video src="/film/8"></video><a href="/old.rmvb">x</a><a href="/voice.amr">y</a>"#),
        "/photo?id=5" => typed("image/webp"),
        "/song/7" => typed("audio/flac"),
        "/film/8" => typed("video/webm; codecs=vp9"),
        "/live/shot.jxl" | "/back.avif" | "/old.rmvb" | "/voice.amr" => typed("application/octet-stream"),
        _ => not_found(),
    })
    .await;
    let rows = LinkGrabberServiceImpl.check(vec![format!("{site}/gallery")], &LinkGrabberSettings::default()).await;
    let mut found: Vec<(String, &str)> = rows.iter().map(|r| (r.filename.rsplit('.').next().unwrap().to_string(), r.category().label())).collect();
    found.sort();
    let want = [("amr", "Music"), ("avif", "Images"), ("flac", "Music"), ("jxl", "Images"), ("rmvb", "Video"), ("webm", "Video"), ("webp", "Images")];
    assert_eq!(found, want.map(|(e, c)| (e.to_string(), c)), "{rows:?}");
}
