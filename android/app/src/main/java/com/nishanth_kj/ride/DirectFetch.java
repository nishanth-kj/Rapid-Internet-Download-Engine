package com.nishanth_kj.ride;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Consumer;
import java.util.function.UnaryOperator;

/**
 * Normal HTTP(S) downloads: one connection, the system's certificates, and what the browser
 * would send (the page the link was on and that site's cookies). No Android classes, so it is
 * tested on a PC against a local server.
 */
public final class DirectFetch {
    private static final int ID_BASE = 300000;
    private static final int MAX_REDIRECTS = 10;
    private static final DirectFetch INSTANCE = new DirectFetch();

    /** Cookies the built-in browser holds for an address, or null. Set by {@link App}. */
    static volatile UnaryOperator<String> cookies = url -> null;
    /** Called when a download starts, stops, finishes or fails, so its state is saved. Set by {@link App}. */
    static volatile Consumer<Snapshot> onChange = s -> { };
    /** link -> the page it was on; many sites only answer with it. */
    private static final ConcurrentHashMap<String, String> PAGES = new ConcurrentHashMap<>();

    public static DirectFetch get() {
        return INSTANCE;
    }

    public static boolean owns(int id) {
        return id > ID_BASE && id < 400000;
    }

    /** Remembers the page a link was found on. */
    public static void foundOn(String url, String page) {
        if (url != null && page != null && page.startsWith("http") && !page.equals(url)) PAGES.put(url, page);
    }

    static String pageOf(String url) {
        return url == null ? null : PAGES.get(url);
    }

    public static final class Snapshot {
        public int id;
        public String url;
        public volatile String path;
        public volatile String name;
        public volatile long downloaded;
        public volatile long total;
        public volatile double speed;
        public volatile int status; // 0 queued, 1 downloading, 2 paused, 3 completed, 4 error
        public volatile String error;
    }

    private static final class Job {
        final Snapshot s = new Snapshot();
        volatile boolean stop;
        String ua;
        Thread thread;
    }

    /** Thrown for problems that are explained to the user as they are. */
    private static final class Refused extends Exception {
        Refused(String message) {
            super(message);
        }
    }

    private final List<Job> jobs = new ArrayList<>();
    private int nextId = ID_BASE + 1;

    public int add(String url, File dest, String ua, String name) {
        Job j = job(url, dest, ua, name, 0);
        start(j, false);
        return j.s.id;
    }

    /** Lists a download from an earlier run of the app without starting it (paused or finished). */
    public int addStopped(String url, File dest, String ua, String name, int status) {
        Job j = job(url, dest, ua, name, status);
        File have = status == 3 ? dest : new File(j.s.path + ".part");
        j.s.downloaded = have.length();
        if (status == 3) j.s.total = have.length();
        return j.s.id;
    }

    private Job job(String url, File dest, String ua, String name, int status) {
        Job j = new Job();
        j.s.url = url;
        j.s.path = dest.getAbsolutePath();
        j.s.name = name == null || name.isEmpty() ? dest.getName() : name;
        j.s.status = status;
        j.ua = ua == null || ua.isEmpty() ? "RIDE/1.0" : ua;
        synchronized (jobs) {
            j.s.id = nextId++;
            jobs.add(j);
        }
        return j;
    }

    /** `fresh` drops what was downloaded so far. */
    private void start(Job j, boolean fresh) {
        synchronized (j) {
            Thread before = j.thread;
            if (before != null) j.stop = true;
            j.s.status = 1;
            j.s.error = null;
            j.thread = new Thread(() -> {
                try {
                    // Resumed right after a pause: two runs must never write one file.
                    if (before != null) before.join();
                } catch (InterruptedException e) {
                    return;
                }
                synchronized (j) {
                    if (j.s.status != 1 || j.thread != Thread.currentThread()) return;
                    j.stop = false;
                }
                if (fresh) dropPart(j);
                run(j, true);
            }, "direct-" + j.s.id);
            j.thread.start();
        }
        onChange.accept(j.s);
    }

    public List<Snapshot> snapshots() {
        List<Snapshot> out = new ArrayList<>();
        synchronized (jobs) {
            for (Job j : jobs) out.add(j.s);
        }
        return out;
    }

    private List<Job> jobs(int id) {
        List<Job> out = new ArrayList<>();
        synchronized (jobs) {
            for (Job j : jobs) if (id < 0 || j.s.id == id) out.add(j);
        }
        return out;
    }

    private void pause(Job j) {
        synchronized (j) {
            if (j.s.status > 1) return;
            j.stop = true;
            j.s.status = 2;
            j.s.speed = 0;
        }
        onChange.accept(j.s);
    }

    public void pause(int id) {
        for (Job j : jobs(id)) pause(j);
    }

    /** Continues a paused download, or tries a failed one again. */
    public void resume(int id) {
        for (Job j : jobs(id)) if (j.s.status == 2 || j.s.status == 4) start(j, false);
    }

    /** Downloads it again from the beginning. */
    public void restart(int id) {
        for (Job j : jobs(id)) start(j, true);
    }

    public void remove(int id, boolean deleteFile) {
        if (id >= 0) dropJobs(id, null, deleteFile);
    }

    /** Drops every job for this address (id can be wrong after a mis-route). */
    public void removeUrl(String url, boolean deleteFile) {
        dropJobs(-1, url, deleteFile);
    }

    /** Takes finished downloads off the list; their files stay. */
    public void clearCompleted() {
        synchronized (jobs) {
            jobs.removeIf(j -> j.s.status == 3);
        }
    }

    private void dropJobs(int id, String url, boolean deleteFile) {
        List<Job> found = new ArrayList<>();
        synchronized (jobs) {
            for (int i = jobs.size() - 1; i >= 0; i--) {
                Job j = jobs.get(i);
                boolean match = (id >= 0 && j.s.id == id) || (url != null && !url.isEmpty() && url.equals(j.s.url));
                if (match) found.add(jobs.remove(i));
            }
        }
        for (Job j : found) {
            boolean finished = j.s.status == 3;
            Thread running;
            synchronized (j) {
                j.stop = true;
                j.s.status = 2;
                running = j.thread;
            }
            if (deleteFile || !finished) {
                // After the last write, so the file doesn't come back.
                new Thread(() -> {
                    try {
                        if (running != null) running.join();
                    } catch (InterruptedException ignored) {
                        // delete anyway
                    }
                    dropPart(j);
                    if (deleteFile && finished) delete(new File(j.s.path));
                }, "direct-delete").start();
            }
        }
    }

    private static void delete(File f) {
        //noinspection ResultOfMethodCallIgnored
        f.delete();
    }

    private static void dropPart(Job j) {
        delete(new File(j.s.path + ".part"));
        delete(new File(j.s.path + ".part.tag"));
        j.s.downloaded = 0;
        j.s.total = 0;
    }

    public void pauseAll() {
        pause(-1);
    }

    public void resumeAll() {
        for (Job j : jobs(-1)) if (j.s.status == 2) start(j, false);
    }

    private static HttpURLConnection open(Job j, long from, String tag) throws Exception {
        URL url = new URL(j.s.url);
        String referer = url.getHost().endsWith("googlevideo.com") ? "https://www.youtube.com/" : pageOf(j.s.url);
        for (int hop = 0; hop <= MAX_REDIRECTS; hop++) {
            HttpURLConnection c = (HttpURLConnection) url.openConnection();
            c.setConnectTimeout(15_000);
            c.setReadTimeout(30_000);
            // Followed here, so each site gets its own cookies and never another site's.
            c.setInstanceFollowRedirects(false);
            c.setRequestProperty("User-Agent", j.ua);
            c.setRequestProperty("Accept", "*/*");
            // The size and the resume position are those of the file itself.
            c.setRequestProperty("Accept-Encoding", "identity");
            if (referer != null) c.setRequestProperty("Referer", referer);
            String cookie = cookies.apply(url.toString());
            if (cookie != null && !cookie.isEmpty()) c.setRequestProperty("Cookie", cookie);
            if (from > 0) {
                c.setRequestProperty("Range", "bytes=" + from + "-");
                c.setRequestProperty("If-Range", tag);
            }
            int code = c.getResponseCode();
            String next = c.getHeaderField("Location");
            if (code < 300 || code >= 400 || next == null) return c;
            c.disconnect();
            url = new URL(url, next);
            if (!url.getProtocol().startsWith("http")) throw new Refused("The site redirected to something that isn't a download");
        }
        throw new Refused("The site keeps redirecting");
    }

    /** What identifies this version of the file: a strong ETag, or the date it changed. */
    private static String tagOf(HttpURLConnection c) {
        String etag = c.getHeaderField("ETag");
        if (etag != null && !etag.startsWith("W/")) return etag;
        return c.getHeaderField("Last-Modified");
    }

    private static String read(File f) {
        if (!f.exists()) return null;
        try (InputStream in = new FileInputStream(f)) {
            byte[] b = new byte[1024];
            int n = in.read(b);
            return n <= 0 ? null : new String(b, 0, n, StandardCharsets.UTF_8);
        } catch (Exception e) {
            return null;
        }
    }

    private static void write(File f, String text) throws Exception {
        if (text == null) {
            delete(f);
            return;
        }
        try (FileOutputStream out = new FileOutputStream(f)) {
            out.write(text.getBytes(StandardCharsets.UTF_8));
        }
    }

    private static String explain(int code) {
        switch (code) {
            case 401:
            case 403: return "The site refused (HTTP " + code + "). Open the page in the browser, sign in if needed, and download from there.";
            case 404:
            case 410: return "The file isn't there any more (HTTP " + code + ")";
            case 429: return "The site says there were too many requests (HTTP 429). Try again later.";
            default: return "The site answered HTTP " + code;
        }
    }

    private void run(Job j, boolean mayStartOver) {
        File part = new File(j.s.path + ".part");
        File tagFile = new File(j.s.path + ".part.tag");
        try {
            String tag = read(tagFile);
            // Without a tag nothing proves that the rest belongs to the same file.
            long existing = tag == null ? 0 : part.length();
            HttpURLConnection c = open(j, existing, tag);
            int code = c.getResponseCode();
            if (code == 416 && existing > 0 && mayStartOver) {
                c.disconnect();
                dropPart(j);
                run(j, false);
                return;
            }
            if (code != 200 && !(code == 206 && existing > 0)) throw new Refused(explain(code));

            boolean append = code == 206;
            long expected;
            if (append) {
                String range = c.getHeaderField("Content-Range");
                Long total = parseRangeTotal(range);
                if (range == null || total == null || !range.trim().equals("bytes " + existing + "-" + (total - 1) + "/" + total)) {
                    throw new Refused("The site sent a different part of the file than asked for");
                }
                expected = total;
            } else {
                existing = 0;
                expected = c.getContentLengthLong();
                String type = c.getContentType() == null ? "" : c.getContentType().toLowerCase(Locale.US);
                if (type.startsWith("text/html") && LinkFinder.namesAFile(j.s.url) && c.getHeaderField("Content-Disposition") == null) {
                    throw new Refused("The site sent a web page instead of the file. Open the page in the browser and download from there.");
                }
                write(tagFile, tagOf(c));
            }
            j.s.downloaded = existing;
            j.s.total = Math.max(expected, 0);
            String sentName = LinkFinder.nameFromDisposition(c.getHeaderField("Content-Disposition"));

            long t0 = System.nanoTime();
            long mark = existing;
            try (InputStream in = c.getInputStream(); FileOutputStream out = new FileOutputStream(part, append)) {
                byte[] buf = new byte[64 * 1024];
                int n;
                while (!j.stop && (n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                    j.s.downloaded += n;
                    double sec = (System.nanoTime() - t0) / 1e9;
                    if (sec >= 1) {
                        j.s.speed = (j.s.downloaded - mark) / sec;
                        mark = j.s.downloaded;
                        t0 = System.nanoTime();
                    }
                }
            } finally {
                c.disconnect();
            }
            if (j.stop) return;
            if (expected >= 0 && part.length() != expected) {
                throw new Refused("The connection ended early (" + part.length() + " of " + expected + " bytes). Resume to get the rest.");
            }
            File dest = new File(j.s.path);
            if (sentName != null) {
                // The name the server gives beats the one guessed from the address.
                File named = new File(dest.getParentFile(), LinkFinder.safeName(sentName));
                if (!named.equals(dest)) dest = freeName(named);
            }
            if (dest.exists() && !dest.delete()) throw new Refused("Couldn't replace " + dest.getName());
            if (!part.renameTo(dest)) throw new Refused("Couldn't save " + dest.getName());
            delete(tagFile);
            synchronized (j) {
                j.s.path = dest.getAbsolutePath();
                j.s.name = dest.getName();
                j.s.total = j.s.downloaded;
                j.s.speed = 0;
                j.s.status = 3;
            }
            onChange.accept(j.s);
        } catch (Exception e) {
            synchronized (j) {
                if (j.stop) return;
                j.s.speed = 0;
                j.s.error = e instanceof Refused ? e.getMessage() : "Connection problem: " + e.getMessage();
                j.s.status = 4;
            }
            onChange.accept(j.s);
        }
    }

    /** "name.ext" -> "name (1).ext" until the file doesn't exist. */
    static File freeName(File f) {
        String name = f.getName();
        int dot = name.lastIndexOf('.');
        String stem = dot > 0 ? name.substring(0, dot) : name;
        String ext = dot > 0 ? name.substring(dot) : "";
        File free = f;
        for (int n = 1; free.exists(); n++) free = new File(f.getParentFile(), stem + " (" + n + ")" + ext);
        return free;
    }

    /** `bytes 100-199/1000` → 1000. Unspecified totals (`*`) return null. */
    static Long parseRangeTotal(String header) {
        if (header == null) return null;
        int slash = header.lastIndexOf('/');
        if (slash < 0 || slash + 1 >= header.length()) return null;
        String total = header.substring(slash + 1).trim();
        if (total.isEmpty() || "*".equals(total)) return null;
        try {
            long n = Long.parseLong(total);
            return n >= 0 ? n : null;
        } catch (NumberFormatException e) {
            return null;
        }
    }
}
