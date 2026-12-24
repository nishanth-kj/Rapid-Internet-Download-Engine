//! Search plugins: install, settings, update, remove and a real search, against a local site.
use crate::support::{app_data, file, not_found, page, serve};
use idm_lib::constants::SearchCategory;
use idm_lib::services::{SearchServiceImpl, SearchServiceTrait, READY_PLUGINS};
use std::sync::atomic::{AtomicBool, Ordering};

/// One test, because all plugins share the app's plugins folder.
#[tokio::test(flavor = "multi_thread")]
async fn plugins_install_search_update_and_uninstall() {
    app_data();
    static NEW_VERSION: AtomicBool = AtomicBool::new(false);
    static GONE: AtomicBool = AtomicBool::new(false);
    let site = serve(|r| match r.path.split('?').next().unwrap() {
        "/shop.json" if GONE.load(Ordering::Relaxed) => not_found(),
        "/shop.json" => {
            let version = if NEW_VERSION.load(Ordering::Relaxed) { "1.10" } else { "1.9" };
            let host = r.header("host").unwrap();
            file(format!(
                r#"{{"name":"Shop","version":"{version}","url":"http://{host}","settings":{{"api_key":"","address":"x"}},
                "search":"http://{host}/find?q={{query}}&k={{setting:api_key}}","results":"items",
                "fields":{{"name":"n","link":"l","seeds":"s","date":"d"}}}}"#
            ).as_bytes())
        }
        "/find" if r.path.contains("q=big%20film") && r.path.ends_with("k=a%26b") => {
            page(r#"{"items":[{"n":"Few","l":"/few.torrent","s":1,"d":"2020-01-0é2"},{"n":"Many","l":"magnet:?xt=urn:btih:1","s":"9"},{"l":"no name"}]}"#)
        }
        "/few.torrent" => file(b"d4:infod4:name3:abcee"),
        "/page.torrent" => page("<html>log in</html>"),
        _ => not_found(),
    })
    .await;
    let s = SearchServiceImpl;
    let shop = || s.installed(&[]).into_iter().find(|p| p.id == "shop");

    // Install from a link, fill in the key, search.
    assert_eq!(s.install_from_url(&format!("{site}/shop.json?raw=1")).await.unwrap(), "Shop");
    s.set_setting("shop", "api_key", "a&b").unwrap();
    let (found, errors) = s.search(&[shop().unwrap()], "big film", SearchCategory::All).await;
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(found.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Many", "Few"], "most seeders first");

    // Results become something the queue can add.
    assert_eq!(s.resolve(&found[0].link).await.unwrap(), found[0].link);
    let saved = s.resolve(&found[1].link).await.unwrap();
    assert!(std::path::Path::new(&saved).starts_with(app_data()) && std::path::Path::new(&saved).exists());
    assert!(s.resolve(&format!("{site}/page.torrent")).await.unwrap_err().contains("didn't return a .torrent"));

    // Up to date, then a newer version: the key stays.
    assert_eq!(s.check_updates().await, (vec![], vec![]));
    NEW_VERSION.store(true, Ordering::Relaxed);
    assert_eq!(s.check_updates().await, (vec!["Shop 1.10".to_string()], vec![]));
    let key = |id: &str, name: &str| s.installed(&[]).into_iter().find(|p| p.id == id).unwrap().settings.into_iter().find(|(k, _)| k == name).unwrap().1;
    assert_eq!((shop().unwrap().version.as_str(), key("shop", "api_key").as_str()), ("1.10", "a&b"));

    // Installing it again keeps the key too; a site that is gone is reported.
    s.install_from_url(&format!("{site}/shop.json")).await.unwrap();
    assert_eq!(key("shop", "api_key"), "a&b");
    GONE.store(true, Ordering::Relaxed);
    let (updated, errors) = s.check_updates().await;
    assert!(updated.is_empty() && errors.len() == 1 && errors[0].contains("404"), "{errors:?}");

    // Bad sources say why.
    assert!(s.install_from_url(&format!("{site}/missing.json")).await.unwrap_err().contains("404"));
    assert!(s.install_from_url("ftp://x/y.json").await.is_err());
    assert!(s.install("bad", "<html>").is_err());

    s.remove("shop");
    assert!(shop().is_none());

    // The plugins that come with the app all install.
    for (id, _, json) in READY_PLUGINS {
        s.install(id, json).unwrap();
        let plugin = s.installed(&[]).into_iter().find(|p| p.id == id).unwrap();
        assert_eq!(SearchServiceImpl::needs_setup(&plugin), ["jackett", "prowlarr"].contains(&id), "{id}");
        s.remove(id);
    }
}

/// What each site answered when its plugin was written, cut down to one result.
#[test]
fn ready_plugins_read_their_sites() {
    let hash = "104db803960067be7f2fdda0eb71acf103807872";
    let samples = [
        ("linuxtracker", format!(r#"<a class="torrent-name" href="/torrents/{hash}/">ubuntu.iso</a> <span>x</span></td> <td class="muted-cell">Oct 16, 2026</td>
            <td class="numeric muted-cell">4.4 GB</td> <td class="numeric seeds stat-stack"> <strong>5</strong> <small>+15 ext</small> </td> <td class="numeric leeches stat-stack"> <strong>2</strong>"#), "ubuntu.iso", format!("magnet:?xt=urn:btih:{hash}&dn=ubuntu.iso"), 4_724_464_025, 5),
        ("ubuntu", format!(r#"<tr><td><code>{hash}</code></td><td><a href="/file?x">ubuntu.iso</a></td><td align="right">1.00GiB</td><td align="right">13</td><td align="right">0</td>"#), "ubuntu.iso", format!("magnet:?xt=urn:btih:{hash}&dn=ubuntu.iso&tr=https%3A%2F%2Ftorrent.ubuntu.com%2Fannounce"), 1 << 30, 13),
        ("foss-torrents", "<item>\n<title>0 A.D. 0.28.0 - Windows</title>\n<link>https://fosstorrents.com/direct-files/0ad.torrent</link>\n<pubDate>Wed, 11 Mar 2026 09:34:38 -0300</pubDate>".into(), "0 A.D. 0.28.0 - Windows", "https://fosstorrents.com/direct-files/0ad.torrent".into(), 0, 0),
        ("debian", r#"<td class="indexcolname"><a href="debian-live.iso.torrent">debian-live.iso.torrent</a></td><td class="indexcollastmod">2026-11-21 12:49  </td>"#.into(), "debian-live.iso", "https://cdimage.debian.org/debian-cd/current-live/amd64/bt-hybrid/debian-live.iso.torrent".into(), 0, 0),
        ("kali-linux", r#"<td class="link"><a href="kali.iso.torrent" title="x">kali.iso.torrent</a></td><td class="size">292.1 KiB</td><td class="date">2026-Dec-22 14:47</td>"#.into(), "kali.iso", "https://cdimage.kali.org/current/kali.iso.torrent".into(), 0, 0),
        ("rocky-linux", r#"<td colspan="2" class="link"><a href="Rocky-10.torrent" title="x">Rocky-10.torrent</a></td><td class="size">   37202</td><td class="date">2026-Nov-16</td>"#.into(), "Rocky-10", "https://download.rockylinux.org/pub/rocky/10/isos/x86_64/Rocky-10.torrent".into(), 0, 0),
        ("qubes-os", r#"<a href="Qubes-R4.torrent">Qubes-R4.torrent</a>     28-Mar-2018 15:06     86K"#.into(), "Qubes-R4", "https://mirrors.edge.kernel.org/qubes/iso/Qubes-R4.torrent".into(), 0, 0),
        ("almalinux", "<a href=\"AlmaLinux-10.torrent\">AlmaLinux-10.torrent</a>     14-Nov-2026 20:56   32524".into(), "AlmaLinux-10", "https://repo.almalinux.org/almalinux/10/isos/x86_64/AlmaLinux-10.torrent".into(), 0, 0),
        ("artix-linux", r#"<a href="https://isos.artixlinux.org/artix.iso.torrent" title="Torrent file for artix.iso">"#.into(), "artix.iso", "https://isos.artixlinux.org/artix.iso.torrent".into(), 0, 0),
        ("devuan", r#"<a href="devuan_jessie.torrent">devuan_jessie.torrent</a>      25-May-2017 17:54      1M"#.into(), "devuan_jessie", "https://files.devuan.org/devuan_jessie.torrent".into(), 0, 0),
        ("libreoffice", r#"by <a href="https://download.documentfoundation.org/libreoffice/stable/1/LibreOffice.msi.torrent" target="_blank">torrent</a>"#.into(), "LibreOffice.msi", "https://download.documentfoundation.org/libreoffice/stable/1/LibreOffice.msi.torrent".into(), 0, 0),
        ("openstreetmap", r#"File</a> (<a href="pbf/planet-latest.osm.pbf.torrent">torrent</a>) (<a href="x">RSS</a>)</b><br><b>90 GB</b>"#.into(), "planet-latest.osm.pbf", "https://planet.openstreetmap.org/pbf/planet-latest.osm.pbf.torrent".into(), 90 << 30, 0),
        ("webtorrent", r#"<li><p>Sintel <a href="https://webtorrent.io/torrents/sintel.torrent">(torrent file)</a>"#.into(), "Sintel", "https://webtorrent.io/torrents/sintel.torrent".into(), 0, 0),
        ("academic-torrents", format!("<item>\n<title>Wild photos</title>\n<category>Dataset</category>\n<infohash>{hash}</infohash>\n<guid>https://academictorrents.com/details/1</guid>\n<description>x</description>\n<size>504</size>"), "Wild photos", format!("magnet:?xt=urn:btih:{hash}&dn=Wild%20photos&tr=https%3A%2F%2Facademictorrents.com%2Fannounce.php"), 504, 0),
        ("arch-linux", r#"{"releases":[{"release_date":"2026-12-01","magnet_uri":"magnet:?xt=urn:btih:a","torrent":{"file_name":"archlinux.iso","file_length":7}}]}"#.into(), "archlinux.iso", "magnet:?xt=urn:btih:a".into(), 7, 0),
        ("kiwix", r#"<dc:issued>2026-11-26T00:00:00Z</dc:issued> <link rel="x" href="https://lb.example/zim/wiki.zim" length="365" />"#.into(), "wiki.zim", "https://lb.example/zim/wiki.zim.torrent".into(), 365, 0),
        ("prowlarr", r#"[{"title":"A","magnetUrl":null,"downloadUrl":"http://127.0.0.1:9696/1/download","size":9,"seeders":3,"leechers":1}]"#.into(), "A", "http://127.0.0.1:9696/1/download".into(), 9, 3),
    ];
    let s = SearchServiceImpl;
    for (id, body, title, link, size, seeds) in samples {
        let json = READY_PLUGINS.iter().find(|p| p.0 == id).unwrap().2;
        let plugin = s.parse_plugin(id, json).unwrap();
        let found = s.parse_results(&plugin, &body, title);
        assert_eq!(found.len(), 1, "{id}");
        assert_eq!((found[0].title.as_str(), &found[0].link, found[0].size, found[0].seeders), (title, &link, size, seeds), "{id}");
        assert!(!plugin.filter || s.parse_results(&plugin, &body, "something else").is_empty(), "{id} must keep only matching names");
    }
}

/// Asks every real site: `IDR_NET_E2E=1 cargo test --test suite -- --ignored ready_plugins_live`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn ready_plugins_live() {
    app_data();
    let s = SearchServiceImpl;
    let mut problems = vec![];
    for (id, query) in [("internet-archive", "bunny"), ("foss-torrents", "linux"), ("linuxtracker", "ubuntu"), ("torrents-csv", "ubuntu"), ("kiwix", "wikipedia"),
        ("ubuntu", "desktop"), ("debian", "live gnome"), ("arch-linux", "arch"), ("kali-linux", "kali"), ("rocky-linux", "rocky"), ("qubes-os", "qubes"), ("academic-torrents", "photographs"), ("webtorrent", "sintel"),
        ("openstreetmap", "planet"), ("libreoffice", "win"), ("almalinux", "alma"), ("artix-linux", "artix"), ("devuan", "devuan")] {
        let plugin = s.parse_plugin(id, READY_PLUGINS.iter().find(|p| p.0 == id).unwrap().2).unwrap();
        let (found, errors) = s.search(&[plugin], query, SearchCategory::All).await;
        let first = if let Some(r) = found.first() { s.resolve(&r.link).await } else { Err("no results".into()) };
        println!("{id}: {} results, {errors:?}, first: {first:?}", found.len());
        if first.is_err() {
            problems.push(id);
        }
    }
    assert!(problems.is_empty(), "{problems:?}");
}

/// Gets 7-Zip the way the Plugins window does, then lists an archive with it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn seven_zip_live() {
    app_data();
    let program = idm_lib::services::ExtractServiceImpl.fetch_seven_zip().await.unwrap();
    assert!(program.starts_with(app_data()));
    assert_eq!(idm_lib::services::ExtractServiceImpl::seven_zip(&Default::default()), Some(program.clone()));
    assert!(std::process::Command::new(program).arg("i").output().unwrap().status.success());
}

/// The list in the repository: the app's own plugins are all in it, and new ones install from it.
#[tokio::test]
async fn reads_the_plugin_list_from_the_repository() {
    app_data();
    let s = SearchServiceImpl;
    let list = s.parse_catalog(include_str!("../../../docs/desktop/search-plugins/index.json"), "https://x.example/p/index.json").unwrap();
    let listed: Vec<_> = list.iter().filter(|c| c.by.is_empty()).map(|c| (c.id.as_str(), c.about.as_str(), c.file.clone())).collect();
    let own: Vec<_> = READY_PLUGINS.iter().map(|(id, about, _)| (*id, *about, format!("https://x.example/p/{id}.json"))).collect();
    assert_eq!(listed, own, "docs/desktop/search-plugins/index.json must list what READY_PLUGINS has");

    let site = serve(|r| match r.path.as_str() {
        "/list/index.json" => file(br#"[{"id":"new-one","about":"New: a site","by":"Someone","file":"files/n.json"},{"id":"../bad","about":"x","file":"a.json"},{"id":"half"},{"id":"odd","about":"x","file":"ftp://a/b"}]"#),
        "/list/files/n.json" => file(br#"{"name":"New one","url":"https://n.example","search":"https://n.example/?q={query}","type":"html","row":"(?P<name>a)(?P<link>b)"}"#),
        _ => not_found(),
    })
    .await;
    let list = s.catalog_from(&format!("{site}/list/index.json")).await.unwrap();
    assert_eq!(list.iter().map(|c| (c.id.as_str(), c.by.as_str())).collect::<Vec<_>>(), [("new-one", "Someone")]);
    assert_eq!(s.install_listed(&list[0]).await.unwrap(), "New one");
    let plugin = s.installed(&[]).into_iter().find(|p| p.id == "new-one").unwrap();
    assert_eq!(plugin.update_url, format!("{site}/list/files/n.json"), "Check for updates knows where it came from");
    s.remove("new-one");
    assert!(s.catalog_from(&format!("{site}/nothing.json")).await.unwrap_err().contains("404"));
    assert!(s.parse_catalog("<html>", "https://x.example/").is_err());
}
