package com.nishanth_kj.ride;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import java.io.File;
import java.nio.file.Files;
import java.util.List;
import java.util.Random;
import java.util.concurrent.CopyOnWriteArrayList;
import org.junit.After;
import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

/** Real downloads from a server on this computer. */
public class DirectFetchTest {
    @Rule public TemporaryFolder folder = new TemporaryFolder();
    private TestServer server;
    private String site;
    private final byte[] data = new byte[600_000];
    private final List<String> requests = new CopyOnWriteArrayList<>();
    private volatile String etag = "\"v1\"";
    private volatile boolean slow;
    private volatile int cutAfter = -1;
    private final DirectFetch fetch = DirectFetch.get();

    @Before
    public void startServer() throws Exception {
        new Random(1).nextBytes(data);
        server = new TestServer(x -> {
            String path = x.target;
            String range = x.header("Range");
            requests.add(path + " range=" + range + " referer=" + x.header("Referer") + " cookie=" + x.header("Cookie"));
            if (path.equals("/moved")) {
                x.add("Location", "/file.bin");
                x.send(302, 0);
            } else if (path.equals("/gone.zip")) {
                x.send(404, 0);
            } else if (path.equals("/login.zip")) {
                x.add("Content-Type", "text/html");
                x.send(200, 5);
                x.out.write("login".getBytes());
            } else {
                if (path.equals("/get")) x.add("Content-Disposition", "attachment; filename=\"re/al; name.zip\"");
                x.add("ETag", etag);
                int from = 0;
                if (range != null && etag.equals(x.header("If-Range"))) {
                    from = Integer.parseInt(range.replaceAll("\\D+", " ").trim().split(" ")[0]);
                    x.add("Content-Range", "bytes " + from + "-" + (data.length - 1) + "/" + data.length);
                }
                x.send(from > 0 ? 206 : 200, data.length - from);
                try {
                    for (int i = from; i < data.length; i += 10_000) {
                        if (cutAfter >= 0 && i >= cutAfter) {
                            cutAfter = -1;
                            throw new java.io.IOException("cut");
                        }
                        x.out.write(data, i, Math.min(10_000, data.length - i));
                        x.out.flush();
                        if (slow) Thread.sleep(20);
                    }
                } catch (Exception e) {
                    // the app went away, or this is the cut
                }
            }
        });
        site = server.address;
    }

    @After
    public void stop() throws Exception {
        for (DirectFetch.Snapshot s : fetch.snapshots()) fetch.remove(s.id, true);
        server.stop();
        DirectFetch.cookies = url -> null;
        DirectFetch.onChange = s -> { };
    }

    private DirectFetch.Snapshot start(String path, String name) {
        int id = fetch.add(site + path, new File(folder.getRoot(), name), null, name);
        for (DirectFetch.Snapshot s : fetch.snapshots()) if (s.id == id) return s;
        throw new AssertionError("not listed");
    }

    private interface Check {
        boolean ok() throws Exception;
    }

    private static void until(String what, Check c) throws Exception {
        long end = System.currentTimeMillis() + 15_000;
        while (!c.ok()) {
            if (System.currentTimeMillis() > end) throw new AssertionError("timed out: " + what);
            Thread.sleep(10);
        }
    }

    private void sameData(DirectFetch.Snapshot s) throws Exception {
        until("finished, is " + s.status + " " + s.error, () -> s.status == 3);
        assertArrayEquals(data, Files.readAllBytes(new File(s.path).toPath()));
        assertFalse(new File(folder.getRoot(), "a.bin.part").exists());
        assertFalse(new File(folder.getRoot(), "a.bin.part.tag").exists());
    }

    @Test
    public void savesTheFileWithPageCookiesAndState() throws Exception {
        List<Integer> states = new CopyOnWriteArrayList<>();
        DirectFetch.onChange = s -> states.add(s.status);
        DirectFetch.cookies = url -> url.contains("/moved") ? "a=1" : "b=2";
        DirectFetch.foundOn(site + "/moved", "https://page.example/x");
        sameData(start("/moved", "a.bin"));
        until("saved", () -> states.contains(3));
        assertEquals("/moved range=null referer=https://page.example/x cookie=a=1", requests.get(0));
        assertEquals("/file.bin range=null referer=https://page.example/x cookie=b=2", requests.get(1));
    }

    @Test
    public void usesTheNameTheServerGivesAndNeverOverwrites() throws Exception {
        assertTrue(new File(folder.getRoot(), "re_al; name.zip").createNewFile());
        DirectFetch.Snapshot s = start("/get", "a.bin");
        sameData(s);
        assertEquals("re_al; name (1).zip", s.name);
    }

    @Test
    public void pausingAndResumingQuicklyKeepsTheFileWhole() throws Exception {
        slow = true;
        DirectFetch.Snapshot s = start("/file.bin", "a.bin");
        for (int i = 1; i <= 4; i++) {
            long want = i * 60_000;
            until("some data", () -> s.downloaded > want);
            fetch.pause(s.id);
            assertEquals(2, s.status);
            fetch.resume(s.id);
        }
        slow = false;
        sameData(s);
        assertTrue(requests.get(1), requests.get(1).contains("range=bytes="));
    }

    @Test
    public void aFileThatChangedStartsOver() throws Exception {
        slow = true;
        DirectFetch.Snapshot s = start("/file.bin", "a.bin");
        until("some data", () -> s.downloaded > 50_000);
        fetch.pause(s.id);
        until("stopped", () -> new File(s.path + ".part").length() > 0);
        etag = "\"v2\"";
        new Random(2).nextBytes(data);
        slow = false;
        fetch.resume(s.id);
        sameData(s);
    }

    @Test
    public void aBrokenConnectionCanBeRetried() throws Exception {
        cutAfter = 200_000;
        DirectFetch.Snapshot s = start("/file.bin", "a.bin");
        until("failed", () -> s.status == 4);
        assertFalse(new File(s.path).exists());
        fetch.resume(s.id);
        sameData(s);
        fetch.restart(s.id);
        until("again", () -> requests.size() >= 3);
        sameData(s);
    }

    @Test
    public void saysWhatWentWrong() throws Exception {
        DirectFetch.Snapshot gone = start("/gone.zip", "g.zip");
        DirectFetch.Snapshot login = start("/login.zip", "l.zip");
        until("both failed", () -> gone.status == 4 && login.status == 4);
        assertTrue(gone.error, gone.error.contains("404"));
        assertTrue(login.error, login.error.contains("web page"));
        assertEquals(0, new File(folder.getRoot(), "l.zip").length());
    }

    @Test
    public void listsEarlierDownloadsWithoutStartingThem() throws Exception {
        File done = folder.newFile("done.zip");
        Files.write(done.toPath(), new byte[7]);
        int a = fetch.addStopped(site + "/file.bin", done, null, "done.zip", 3);
        int b = fetch.addStopped(site + "/file.bin?2", new File(folder.getRoot(), "a.bin"), null, null, 2);
        for (DirectFetch.Snapshot s : fetch.snapshots()) if (s.id == a) assertEquals(7, s.total);
        assertTrue(requests.isEmpty());
        fetch.clearCompleted();
        assertEquals(1, fetch.snapshots().size());
        assertTrue(done.exists());
        fetch.resumeAll();
        DirectFetch.Snapshot s = fetch.snapshots().get(0);
        assertEquals(b, s.id);
        sameData(s);
        fetch.remove(b, true);
        until("deleted", () -> !new File(s.path).exists());
    }
}
