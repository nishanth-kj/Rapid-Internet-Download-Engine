package com.nishanth_kj.ride;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.TreeSet;
import org.junit.Test;

/** The same cases as the desktop app's core/tests/utils/page_links.rs. */
public class LinkFinderTest {
    private static void finds(String text, String... want) {
        assertEquals(text, Arrays.asList(want), LinkFinder.findLinks(text));
    }

    @Test
    public void findsLinksInAnyPastedText() {
        finds("https://a.example/1.zip\nhttps://a.example/2.zip https://a.example/1.zip", "https://a.example/1.zip", "https://a.example/2.zip");
        finds("Get it here (https://a.example/x.zip), or at https://b.example/y.", "https://a.example/x.zip", "https://b.example/y");
        finds("https://en.example/wiki/Rust_(film)", "https://en.example/wiki/Rust_(film)");
        finds("https://a.example/1.ziphttps://b.example/2.zip", "https://a.example/1.zip", "https://b.example/2.zip");
        finds("https://web.example/2020/https://old.example/a.zip", "https://web.example/2020/https://old.example/a.zip");
        finds("hxxps://a[.]example/x.rar", "https://a.example/x.rar");
        finds("www.a.example/page", "https://www.a.example/page");
        finds("mirror: files.example.org/pub/x.iso and readme.txt or a/b.zip", "https://files.example.org/pub/x.iso");
        finds("b.example.org/1.zip then https://a.example/2.zip", "https://b.example.org/1.zip", "https://a.example/2.zip");
        finds("{\"file\":\"https:\\/\\/a.example\\/v.mp4?a=1\\u0026b=2\"}", "https://a.example/v.mp4?a=1&b=2");
        finds("<a href=\"https://a.example/x?a=1&amp;b=2\">x</a>", "https://a.example/x?a=1&b=2");
        finds("[url=https://a.example/x.zip]x[/url]", "https://a.example/x.zip");
        finds("magnet:?xt=urn:btih:abc&dn=My+Name, thanks", "magnet:?xt=urn:btih:abc&dn=My+Name");
        finds("https://a.example/img[01-03].jpg", "https://a.example/img[01-03].jpg");
        finds("ftp://no me@www.mail.example https:// magnet:? plain words");
        finds("");
        finds(null);
    }

    @Test
    public void unwrapsLeavingLinks() {
        assertEquals("https://a.example/x.zip", LinkFinder.unwrapRedirect("https://www.google.com/url?sa=t&url=https%3A%2F%2Fa.example%2Fx.zip"));
        assertEquals("https://a.example/", LinkFinder.unwrapRedirect("https://www.youtube.com/redirect?q=https%3A%2F%2Fa.example%2F"));
        for (String same : new String[]{"https://www.google.com/url?sa=t", "https://a.example/url?q=https%3A%2F%2Fb.example", "nonsense"}) {
            assertEquals(same, LinkFinder.unwrapRedirect(same));
        }
    }

    @Test
    public void knowsFilesTypesAndSingleVideos() {
        for (String yes : new String[]{"https://a.example/x.ZIP?k=1", "https://a.example/x.7z.001", "https://a.example/x.r05", "https://a.example/s.m3u8", "https://a.example/s.srt"}) {
            assertTrue(yes, LinkFinder.namesAFile(yes));
        }
        for (String no : new String[]{"https://a.example/", "https://a.example/page.html", "https://a.example/a.php", "https://a.example/v1.2/", "nonsense"}) {
            assertFalse(no, LinkFinder.namesAFile(no));
        }
        for (String yes : new String[]{"https://www.youtube.com/watch?list=1&v=aqz-KE-bpKQ", "https://youtu.be/aqz-KE-bpKQ", "https://player.vimeo.com/video/1084537"}) {
            assertTrue(yes, LinkFinder.isSingleVideo(yes));
        }
        for (String no : new String[]{"https://www.youtube.com/@someone", "https://notyoutube.com/watch?v=aqz-KE-bpKQ", "https://a.example/?u=https://youtu.be/aqz-KE-bpKQ", null}) {
            assertFalse(LinkFinder.isSingleVideo(no));
        }
        String[][] types = {{"https://a.example/a.mkv?x=1.zip", "video"}, {"https://a.example/a.mp3", "audio"}, {"https://a.example/a.webp", "image"},
                {"https://a.example/a.ass", "subtitle"}, {"https://a.example/a.pdf", "document"}, {"https://a.example/a.iso", "compressed"}, {"https://a.example/a.7z.002", "compressed"},
                {"https://a.example/a.apk", "program"}, {"https://a.example/a.torrent", "torrent"}, {"magnet:?xt=1", "torrent"}, {"https://youtu.be/aqz-KE-bpKQ", "video"},
                {"https://a.example/a", "other"}, {null, "other"}};
        for (String[] t : types) assertEquals(t[0], t[1], LinkFinder.typeOf(t[0]));
        assertEquals("my file+1.zip", LinkFinder.fileName("https://a.example/d/my%20file+1.zip?x=/y.rar"));
    }

    private static final String PAGE = "<html><head><title> My  album &amp; more </title><base href=\"/files/\"><link rel=\"icon\" href=\"fav.ico\">\n"
            + "<meta property=\"og:video\" content=\"https://cdn.example/og.mp4\"><meta name=\"description\" content=\"see a/b for it\"></head><body>\n"
            + "<!-- <a href=\"hidden.zip\">old</a> -->\n"
            + "<a href=\"a.zip#top\">A</a> <A HREF='../b.PDF'>B</A> <a href=c.rar>C</a>\n"
            + "<a href=\"magnet:?xt=urn:btih:abc&amp;dn=x\">M</a>\n"
            + "<a href=\"/download?id=5\">D</a> <a href=\"/get/9\" download>E</a> <a href=\"/about\">About</a> <a href=\"mailto:x@y\">m</a>\n"
            + "<a href=\"https://www.google.com/url?q=https%3A%2F%2Fo.example%2Fg.zip\">G</a>\n"
            + "<video poster=\"p.jpg\"><source src=\"clip.webm\"><source src=\"/stream/77\"><track src=\"en.vtt\"></video>\n"
            + "<img src=\"small.jpg\" srcset=\"m.jpg 480w, l.jpg 1080w\"> <img data-src=\"lazy.png\" src=\"logo.svg\">\n"
            + "<iframe src=\"https://www.youtube.com/embed/aqz-KE-bpKQ\"></iframe> <iframe src=\"https://player.example/e/1\"></iframe> <iframe src=\"doc.pdf\"></iframe>\n"
            + "<a href=\"https://youtu.be/dQw4w9WgXcQ\">v</a>\n"
            + "<div data-file=\"https://cdn.example/data.mp3\" data-id=\"5\" data-json='{\"a\":\"b/c\"}'></div>\n"
            + "<script>var p = {\"hls\":\"https:\\/\\/cdn.example\\/live\\/master.m3u8?t=1\\u0026u=2\", css:\"https://cdn.example/x.css\"};</script></body></html>";

    @Test
    public void findsEverythingOnAPage() {
        LinkFinder.PageLinks p = LinkFinder.scanPage(PAGE, "https://site.example/dir/page.html");
        assertEquals("My album & more", p.title);
        String f = "https://site.example/files/";
        assertEquals(new TreeSet<>(Arrays.asList(
                "https://cdn.example/og.mp4", f + "a.zip", "https://site.example/b.PDF", f + "c.rar", "magnet:?xt=urn:btih:abc&dn=x",
                "https://o.example/g.zip", f + "p.jpg", f + "clip.webm", f + "en.vtt", f + "small.jpg", f + "l.jpg", f + "lazy.png", f + "doc.pdf",
                "https://cdn.example/data.mp3", "https://cdn.example/live/master.m3u8?t=1&u=2")), new TreeSet<>(p.files));
        assertEquals(Arrays.asList("https://site.example/download?id=5", "https://site.example/get/9", "https://site.example/stream/77"), p.maybe);
        assertEquals(Arrays.asList("https://www.youtube.com/embed/aqz-KE-bpKQ", "https://youtu.be/dQw4w9WgXcQ"), p.videos);
        assertEquals(Collections.singletonList("https://player.example/e/1"), p.frames);
        assertTrue(LinkFinder.scanPage(PAGE, "nonsense").files.isEmpty());
        assertTrue(LinkFinder.scanPage(null, "https://a.example/").files.isEmpty());
    }

    @Test
    public void copesWithBrokenAndHugePages() {
        List<String> odd = LinkFinder.scanPage("<!-- open <a href='/../../my file é.zip'>x</a><a href='javascript:x.zip'>", "https://a.example/d/").files;
        assertEquals(Collections.singletonList("https://a.example/my%20file%20%C3%A9.zip"), odd);
        StringBuilder big = new StringBuilder("<div data-x=\"");
        for (int i = 0; i < 200_000; i++) big.append("ab ");
        big.append("\"><a ");
        for (int i = 0; i < 50_000; i++) big.append("x").append(i).append("=1 ");
        big.append("href='end.zip'>");
        assertEquals(Collections.singletonList("https://a.example/end.zip"), LinkFinder.scanPage(big.toString(), "https://a.example/").files);
    }

    @Test
    public void readsNamesServersSend() {
        String[][] cases = {{"attachment; filename=plain.zip", "plain.zip"}, {"attachment; filename=\"report; final=1.zip\"", "report; final=1.zip"},
                {"attachment; filename=\"old.zip\"; filename*=UTF-8''n%C3%A4me%20%3D1.zip", "n\u00e4me =1.zip"}, {"attachment; FileName*=utf-8'en'x+y.zip; filename=old.zip", "x+y.zip"},
                {"attachment; filename=\"a \\\"b\\\".zip\"; size=3", "a \"b\".zip"}, {"attachment", null}, {"attachment; filename=\"\"", null}, {null, null}};
        for (String[] c : cases) assertEquals(c[0], c[1], LinkFinder.nameFromDisposition(c[0]));
        assertNull(LinkFinder.nameFromDisposition("inline; size=3"));
        assertEquals("a_b_c.zip", LinkFinder.safeName("a/b:c.zip"));
        assertEquals("download", LinkFinder.safeName(".."));
        StringBuilder longName = new StringBuilder();
        for (int i = 0; i < 300; i++) longName.append('x');
        assertEquals(144, LinkFinder.safeName(longName + ".zip").length());
    }

    /** Pages made to keep a pattern busy must not freeze the Link Grabber. */
    @Test(timeout = 5000)
    public void hostilePagesAreReadQuickly() {
        for (String piece : new String[]{"<title", "<a ", "<title>"}) {
            LinkFinder.scanPage(repeat(piece, 200_000), "https://x.example/");
        }
        String commas = repeat(",", 200_000), sizes = repeat("w", 200_000);
        LinkFinder.scanPage("<img srcset=\"a.jpg" + commas + "b 1" + sizes + "z\">", "https://x.example/");
        HlsPlaylist.attributes("#EXT-X-KEY:" + repeat("-", 200_000));
    }

    private static String repeat(String s, int times) {
        StringBuilder b = new StringBuilder(s.length() * times);
        for (int i = 0; i < times; i++) b.append(s);
        return b.toString();
    }
}
