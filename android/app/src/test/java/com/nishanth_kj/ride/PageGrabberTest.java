package com.nishanth_kj.ride;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.CopyOnWriteArrayList;
import org.junit.After;
import org.junit.Before;
import org.junit.Test;

/** Searches real pages from a server on this computer. */
public class PageGrabberTest {
    private TestServer server;
    private String site;
    private final List<PageGrabber.Row> rows = new CopyOnWriteArrayList<>();

    private static final String PAGE = "<a href='/a.zip'>A</a><a href='/gone.pdf'>G</a><a href='/download?id=5'>D</a><a href='/download?id=6'>not a file</a>"
            + "<img src='/pic.jpg'><iframe src='/player'></iframe><a href='magnet:?xt=urn:btih:abc&dn=My+Film'>M</a><a href='https://youtu.be/aqz-KE-bpKQ'>Y</a><a href='https://vimeo.com/12345678'>V</a>";

    @Before
    public void start() throws Exception {
        server = new TestServer(x -> {
            String path = x.target;
            String type = "application/octet-stream";
            String body = "0123456789";
            int code = 200;
            if (path.equals("/page") || path.equals("/empty") || path.equals("/download?id=6")) {
                type = "text/html; charset=utf-8";
                body = path.equals("/page") ? PAGE : "<p>hello</p>";
            } else if (path.equals("/player")) {
                type = "text/html";
                body = "<script>file:\"https:\\/\\/cdn.example\\/live\\/master.m3u8\"</script>";
            } else if (path.equals("/download?id=5")) {
                x.add("Content-Disposition", "attachment; filename=\"Report 5.pdf\"");
            } else if (path.equals("/moved")) {
                x.add("Location", "/page");
                code = 302;
            } else if (path.equals("/clip")) {
                type = "video/mp4";
            } else if (path.startsWith("/gone")) {
                code = 404;
            } else if (x.header("Range") != null) {
                x.add("Content-Range", "bytes 0-0/12345");
                code = 206;
                body = "0";
            }
            x.add("Content-Type", type);
            byte[] b = body.getBytes(StandardCharsets.UTF_8);
            x.send(code, b.length);
            x.out.write(b);
        });
        site = server.address;
    }

    @After
    public void stop() throws Exception {
        server.stop();
    }

    private Map<String, PageGrabber.Row> grab(String... links) throws Exception {
        rows.clear();
        PageGrabber g = new PageGrabber("test", rows::add, () -> { });
        g.addLinks(Arrays.asList(links));
        g.finish();
        Map<String, PageGrabber.Row> byName = new TreeMap<>();
        for (PageGrabber.Row r : rows) byName.put(r.name, r);
        return byName;
    }

    @Test
    public void listsEverythingOnAPage() throws Exception {
        Map<String, PageGrabber.Row> r = grab(site + "/moved");
        assertEquals("[My Film, Report 5.pdf, YouTube video aqz-KE-bpKQ, a.zip, gone.pdf, master.m3u8, pic.jpg]", r.keySet().toString());
        assertEquals(12345, r.get("a.zip").size);
        assertEquals(site + "/page", r.get("a.zip").page);
        assertEquals(site + "/page", DirectFetch.pageOf(site + "/a.zip"));
        assertEquals("document", r.get("Report 5.pdf").type);
        assertEquals("video", r.get("master.m3u8").type);
        assertEquals("torrent", r.get("My Film").type);
        assertFalse("pictures aren't ticked", r.get("pic.jpg").checked);
        assertEquals("HTTP 404", r.get("gone.pdf").error);
        assertFalse(r.get("gone.pdf").checked);
        assertTrue(r.get("a.zip").checked && r.get("Report 5.pdf").checked);
    }

    @Test
    public void takesFilesAndSaysWhatIsWrongWithTheRest() throws Exception {
        Map<String, PageGrabber.Row> r = grab(site + "/b.jpg", site + "/clip", site + "/empty", site + "/gone", "http://127.0.0.1:1/x");
        assertTrue("a pasted picture is wanted", r.get("b.jpg").checked);
        assertNull(r.get("b.jpg").page);
        assertEquals("video", r.get("clip").type);
        assertEquals(10, r.get("clip").size);
        assertEquals("nothing to download on this page", r.get(site + "/empty").error);
        assertEquals("HTTP 404", r.get(site + "/gone").error);
        assertEquals("no answer", r.get("http://127.0.0.1:1/x").error);
    }

    @Test
    public void whatThePageLoadedIsListedOnceAndStopStops() throws Exception {
        rows.clear();
        PageGrabber g = new PageGrabber("test", rows::add, () -> { });
        g.addLoaded(site + "/seg.mp4", site + "/page", "video");
        g.addLoaded(site + "/seg.mp4", site + "/page", "video");
        g.addLoaded("blob:x", null, "video");
        g.finish();
        assertEquals(1, rows.size());
        assertEquals(12345, rows.get(0).size);
        g.stop();
        g.addLinks(Arrays.asList(site + "/a.zip"));
        assertEquals(1, rows.size());
    }
}
