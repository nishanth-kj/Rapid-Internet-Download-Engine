use idm_lib::utils::{find_links, is_single_video, names_a_file, scan_page, unwrap_redirect};

#[test]
fn finds_links_in_any_pasted_text() {
    for (text, want) in [
        ("https://a.example/1.zip\nhttps://a.example/2.zip https://a.example/1.zip", vec!["https://a.example/1.zip", "https://a.example/2.zip"]),
        ("Get it here (https://a.example/x.zip), or at https://b.example/y.", vec!["https://a.example/x.zip", "https://b.example/y"]),
        ("https://en.example/wiki/Rust_(film)", vec!["https://en.example/wiki/Rust_(film)"]),
        ("https://a.example/1.ziphttps://b.example/2.zip", vec!["https://a.example/1.zip", "https://b.example/2.zip"]),
        ("https://web.example/2020/https://old.example/a.zip", vec!["https://web.example/2020/https://old.example/a.zip"]),
        ("hxxps://a[.]example/x.rar", vec!["https://a.example/x.rar"]),
        ("www.a.example/page", vec!["https://www.a.example/page"]),
        ("mirror: files.example.org/pub/x.iso and readme.txt or a/b.zip", vec!["https://files.example.org/pub/x.iso"]),
        (r#"{"file":"https:\/\/a.example\/v.mp4?a=1\u0026b=2"}"#, vec!["https://a.example/v.mp4?a=1&b=2"]),
        (r#"<a href="https://a.example/x?a=1&amp;b=2">x</a>"#, vec!["https://a.example/x?a=1&b=2"]),
        ("[url=https://a.example/x.zip]x[/url]", vec!["https://a.example/x.zip"]),
        ("magnet:?xt=urn:btih:abc&dn=My+Name, thanks", vec!["magnet:?xt=urn:btih:abc&dn=My+Name"]),
        ("https://a.example/img[01-03].jpg", vec!["https://a.example/img[01-03].jpg"]),
        ("ftp://no me@www.mail.example https:// magnet:? plain words", vec![]),
    ] {
        assert_eq!(find_links(text), want, "{text}");
    }
}

#[test]
fn a_torrent_file_on_this_computer_is_a_link() {
    let file = std::env::temp_dir().join(format!("ride links {}.torrent", std::process::id()));
    std::fs::write(&file, "x").unwrap();
    let path = file.to_string_lossy().into_owned();
    assert_eq!(find_links(&format!("\"{path}\"")), vec![path]);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn unwraps_leaving_links() {
    assert_eq!(unwrap_redirect("https://www.google.com/url?sa=t&url=https%3A%2F%2Fa.example%2Fx.zip"), "https://a.example/x.zip");
    assert_eq!(unwrap_redirect("https://www.youtube.com/redirect?q=https%3A%2F%2Fa.example%2F"), "https://a.example/");
    assert_eq!(unwrap_redirect("https://www.google.com/url?sa=t"), "https://www.google.com/url?sa=t");
    assert_eq!(unwrap_redirect("https://a.example/url?q=https%3A%2F%2Fb.example"), "https://a.example/url?q=https%3A%2F%2Fb.example");
    assert_eq!(unwrap_redirect("nonsense"), "nonsense");
}

#[test]
fn knows_files_and_single_videos() {
    for yes in ["https://a.example/x.ZIP?k=1", "https://a.example/x.7z.001", "https://a.example/x.r05", "https://a.example/s.m3u8", "https://a.example/s.srt"] {
        assert!(names_a_file(yes), "{yes}");
    }
    for no in ["https://a.example/", "https://a.example/page.html", "https://a.example/a.php", "https://a.example/v1.2/", "nonsense"] {
        assert!(!names_a_file(no), "{no}");
    }
    for yes in ["https://www.youtube.com/watch?list=1&v=aqz-KE-bpKQ", "https://youtu.be/aqz-KE-bpKQ", "https://player.vimeo.com/video/1084537"] {
        assert!(is_single_video(yes), "{yes}");
    }
    for no in ["https://www.youtube.com/@someone", "https://notyoutube.com/watch?v=aqz-KE-bpKQ", "https://a.example/?u=https://youtu.be/aqz-KE-bpKQ"] {
        assert!(!is_single_video(no), "{no}");
    }
}

#[test]
fn finds_everything_on_a_page() {
    let html = r#"<html><head><title> My  album &amp; more </title><base href="/files/"><link rel="icon" href="fav.ico">
      <meta property="og:video" content="https://cdn.example/og.mp4"><meta name="description" content="see a/b for it"></head><body>
      <!-- <a href="hidden.zip">old</a> -->
      <a href="a.zip#top">A</a> <A HREF='../b.PDF'>B</A> <a href=c.rar>C</a>
      <a href="magnet:?xt=urn:btih:abc&amp;dn=x">M</a>
      <a href="/download?id=5">D</a> <a href="/get/9" download>E</a> <a href="/about">About</a> <a href="mailto:x@y">m</a>
      <a href="https://www.google.com/url?q=https%3A%2F%2Fo.example%2Fg.zip">G</a>
      <video poster="p.jpg"><source src="clip.webm"><source src="/stream/77"><track src="en.vtt"></video>
      <img src="small.jpg" srcset="m.jpg 480w, l.jpg 1080w"> <img data-src="lazy.png" src="logo.svg">
      <iframe src="https://www.youtube.com/embed/aqz-KE-bpKQ"></iframe> <iframe src="https://player.example/e/1"></iframe> <iframe src="doc.pdf"></iframe>
      <a href="https://youtu.be/dQw4w9WgXcQ">v</a>
      <div data-file="https://cdn.example/data.mp3" data-id="5" data-json='{"a":"b/c"}'></div>
      <script>var p = {"hls":"https:\/\/cdn.example\/live\/master.m3u8?t=1\u0026u=2", css:"https://cdn.example/x.css"};</script></body></html>"#;
    let p = scan_page(html, "https://site.example/dir/page.html");
    assert_eq!(p.title, "My album & more");
    let mut files = p.files.clone();
    files.sort();
    let mut want = vec![
        "https://cdn.example/og.mp4", "https://site.example/files/a.zip", "https://site.example/b.PDF", "https://site.example/files/c.rar", "magnet:?xt=urn:btih:abc&dn=x",
        "https://o.example/g.zip", "https://site.example/files/p.jpg", "https://site.example/files/clip.webm", "https://site.example/files/en.vtt",
        "https://site.example/files/small.jpg", "https://site.example/files/l.jpg", "https://site.example/files/lazy.png", "https://site.example/files/doc.pdf",
        "https://cdn.example/data.mp3", "https://cdn.example/live/master.m3u8?t=1&u=2",
    ];
    want.sort();
    assert_eq!(files, want);
    assert_eq!(p.maybe, ["https://site.example/download?id=5", "https://site.example/get/9", "https://site.example/stream/77"]);
    assert_eq!(p.videos, ["https://www.youtube.com/embed/aqz-KE-bpKQ", "https://youtu.be/dQw4w9WgXcQ"]);
    assert_eq!(p.frames, ["https://player.example/e/1"]);
    assert_eq!(scan_page(html, "nonsense"), Default::default());
}
