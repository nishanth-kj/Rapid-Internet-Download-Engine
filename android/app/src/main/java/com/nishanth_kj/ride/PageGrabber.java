package com.nishanth_kj.ride;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * Turns links and web pages into a list of things to download: files, streams, magnets and
 * videos, with their real names and sizes. No Android classes, so it is tested on a PC.
 */
public final class PageGrabber {
    /** One thing that can be downloaded. */
    public static final class Row {
        public final String url;
        /** The page it was found on, or null. */
        public final String page;
        public final int order;
        public volatile String name;
        public volatile String type;
        public volatile long size;
        public volatile String error;
        public volatile boolean checked;

        Row(String url, String page, int order, String name, String type) {
            this.url = url;
            this.page = page;
            this.order = order;
            this.name = name;
            this.type = type;
            // Pictures of a page are mostly its decoration: listed, but not ticked.
            this.checked = page == null || !type.equals("image");
        }
    }

    private static final int MAX_FRAMES = 8;
    private static final int MAX_ROWS = 2000;
    private static final int MAX_ASKED = 300;
    private static final int MAX_PAGE_BYTES = 8 * 1024 * 1024;

    private final String userAgent;
    private final Consumer<Row> onRow;
    private final Runnable onUpdate;
    private final Set<String> seen = new HashSet<>();
    private final ExecutorService pool = Executors.newFixedThreadPool(6);
    private int asked;
    private volatile boolean stopped;

    /** `onRow` gets every new row; `onUpdate` runs when a row learned its name, size or error. */
    public PageGrabber(String userAgent, Consumer<Row> onRow, Runnable onUpdate) {
        this.userAgent = userAgent;
        this.onRow = onRow;
        this.onUpdate = onUpdate;
    }

    public void stop() {
        stopped = true;
        pool.shutdownNow();
    }

    /** Waits until everything that was asked is answered. */
    public void finish() throws InterruptedException {
        pool.shutdown();
        pool.awaitTermination(3, TimeUnit.MINUTES);
    }

    private synchronized Row row(String url, String page, String name, String type) {
        if (stopped || seen.size() >= MAX_ROWS || !seen.add(url)) return null;
        String shown = name != null && !name.isEmpty() ? name : nameOf(url);
        Row r = new Row(url, page, seen.size(), shown, type != null ? type : LinkFinder.typeOf(url));
        if (page != null) DirectFetch.foundOn(url, page);
        onRow.accept(r);
        return r;
    }

    static String nameOf(String url) {
        if (url.regionMatches(true, 0, "magnet:", 0, 7)) {
            int dn = url.indexOf("dn=");
            if (dn < 0) return "Torrent";
            int end = url.indexOf('&', dn);
            try {
                return java.net.URLDecoder.decode(end < 0 ? url.substring(dn + 3) : url.substring(dn + 3, end), "UTF-8");
            } catch (Exception e) {
                return "Torrent";
            }
        }
        String name = LinkFinder.fileName(url);
        return name.isEmpty() ? url : LinkFinder.safeName(name);
    }

    /** Pasted or shared links: files are listed, web pages are searched. Call off the main thread. */
    public void addLinks(List<String> links) {
        for (String link : links) {
            if (stopped) return;
            if (isReady(link)) {
                addFile(link, null);
            } else {
                look(link, null, true, true);
            }
        }
    }

    /** Nothing to ask first: the engines take these as they are. */
    private static boolean isReady(String link) {
        return LinkFinder.typeOf(link).equals("torrent") || YoutubeHelper.isWatchUrl(link) || LinkFinder.namesAFile(link);
    }

    private void addFile(String url, String page) {
        boolean video = YoutubeHelper.isWatchUrl(url);
        Row r = row(url, page, video ? "YouTube video " + YoutubeHelper.videoId(url) : null, null);
        if (r == null || video || r.type.equals("torrent")) return;
        ask(r);
    }

    private void ask(Row r) {
        if (isPlaylist(r.url)) return; // a playlist's size says nothing
        synchronized (this) {
            if (asked++ >= MAX_ASKED) return;
        }
        try {
            pool.execute(() -> measure(r));
        } catch (RejectedExecutionException ignored) {
            // the window was closed
        }
    }

    private void measure(Row r) {
        try {
            HttpURLConnection c = open(r.url, r.page, true);
            try {
                int code = c.getResponseCode();
                if (code >= 400 && code != 416) {
                    r.error = "HTTP " + code;
                    if (code == 404 || code == 410) r.checked = false;
                } else {
                    describe(r, c);
                }
            } finally {
                c.disconnect();
            }
        } catch (Exception e) {
            r.error = "no answer";
        }
        if (!stopped) onUpdate.run();
    }

    private static void describe(Row r, HttpURLConnection c) {
        Long total = DirectFetch.parseRangeTotal(c.getHeaderField("Content-Range"));
        r.size = total != null ? total : Math.max(0, c.getContentLengthLong());
        String name = LinkFinder.nameFromDisposition(c.getHeaderField("Content-Disposition"));
        if (name != null) r.name = LinkFinder.safeName(name);
    }

    /** Asks for the first byte only: tells name and size without downloading the file. */
    private HttpURLConnection open(String url, String page, boolean firstByte) throws Exception {
        String at = url;
        for (int hop = 0; hop < 10; hop++) {
            HttpURLConnection c = (HttpURLConnection) new URL(at).openConnection();
            c.setInstanceFollowRedirects(false);
            c.setConnectTimeout(10_000);
            c.setReadTimeout(15_000);
            c.setRequestProperty("User-Agent", userAgent);
            c.setRequestProperty("Accept", "text/html,*/*;q=0.8");
            if (firstByte) {
                c.setRequestProperty("Accept-Encoding", "identity");
                c.setRequestProperty("Range", "bytes=0-0");
            }
            if (page != null) c.setRequestProperty("Referer", page);
            String cookie = DirectFetch.cookies.apply(at);
            if (cookie != null && !cookie.isEmpty()) c.setRequestProperty("Cookie", cookie);
            int code = c.getResponseCode();
            String next = c.getHeaderField("Location");
            if (code < 300 || code >= 400 || next == null) return c;
            c.disconnect();
            at = new URL(new URL(at), next).toString();
            if (!at.startsWith("http")) break;
        }
        throw new Exception("too many redirects");
    }

    /** Opens an address: a web page is searched, anything else is listed as a file. */
    private void look(String url, String page, boolean frames, boolean pasted) {
        String problem;
        try {
            HttpURLConnection c = open(url, page, false);
            try {
                int code = c.getResponseCode();
                String type = c.getContentType() == null ? "" : c.getContentType().toLowerCase(Locale.US);
                if (code >= 400) {
                    problem = "HTTP " + code;
                } else if (type.startsWith("text/html") || type.startsWith("application/xhtml")) {
                    int before;
                    synchronized (this) {
                        before = seen.size();
                    }
                    addPage(read(c), c.getURL().toString(), frames);
                    synchronized (this) {
                        if (seen.size() > before) return;
                    }
                    problem = "nothing to download on this page";
                } else {
                    Row r = row(url, page, null, typeOfAnswer(url, type, c));
                    if (r != null) {
                        describe(r, c);
                        onUpdate.run();
                    }
                    return;
                }
            } finally {
                c.disconnect();
            }
        } catch (Exception e) {
            problem = "no answer";
        }
        if (!pasted) return;
        Row r = row(url, page, url, "other");
        if (r != null) {
            r.error = problem;
            r.checked = false;
            onUpdate.run();
        }
    }

    private static String typeOfAnswer(String url, String contentType, HttpURLConnection c) {
        String name = LinkFinder.nameFromDisposition(c.getHeaderField("Content-Disposition"));
        String type = LinkFinder.typeOfName(name != null ? name : LinkFinder.fileName(url));
        if (!type.equals("other")) return type;
        for (String kind : new String[]{"video", "audio", "image"}) if (contentType.startsWith(kind + "/")) return kind;
        return "other";
    }

    private static String read(HttpURLConnection c) throws Exception {
        try (InputStream in = c.getInputStream(); ByteArrayOutputStream out = new ByteArrayOutputStream()) {
            byte[] buf = new byte[16 * 1024];
            int n;
            while ((n = in.read(buf)) > 0 && out.size() < MAX_PAGE_BYTES) out.write(buf, 0, n);
            return new String(out.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    /** Lists everything on a page. `frames` also searches the pages shown inside it. */
    public void addPage(String html, String url, boolean frames) {
        LinkFinder.PageLinks found = LinkFinder.scanPage(html, url);
        for (String v : found.videos) if (YoutubeHelper.isWatchUrl(v)) addFile(v, url);
        for (String f : found.files) addFile(f, url);
        List<Runnable> more = new ArrayList<>();
        for (String m : found.maybe) more.add(() -> look(m, url, false, false));
        if (frames) {
            for (String f : found.frames.subList(0, Math.min(MAX_FRAMES, found.frames.size()))) more.add(() -> look(f, url, false, false));
        }
        for (Runnable r : more.subList(0, Math.min(100, more.size()))) {
            if (stopped) return;
            // On this thread: the pool may be waiting for these answers.
            r.run();
        }
    }

    /** Something the page already loaded (a player's stream, for example). */
    public void addLoaded(String url, String page, String kind) {
        if (url == null || !url.startsWith("http")) return;
        Row r = row(url, page, null, kind);
        if (r != null) ask(r);
    }

    private static boolean isPlaylist(String url) {
        String ext = LinkFinder.extension(LinkFinder.fileName(url));
        return ext.equals("m3u8") || ext.equals("mpd");
    }
}
