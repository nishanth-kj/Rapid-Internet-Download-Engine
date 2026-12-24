package com.nishanth_kj.ride;

import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMuxer;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.concurrent.Executors;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Future;
import java.util.function.Consumer;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Arrays;
import java.util.Locale;
import java.util.Map;
import javax.crypto.Cipher;
import javax.crypto.spec.IvParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * Downloads HLS video streams (.m3u8): best variant, segments fetched in parallel and
 * written in order into one .ts file. Encrypted streams are refused. Resume starts over.
 */
public final class HlsEngine {
    private static final String TAG = "IDR_Hls";
    private static final int ID_BASE = 200000;
    private static final int PARALLEL = 4;
    private static final String UA = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36";
    /** Called when a download starts, stops, finishes or fails, so its state is saved. Set by {@link App}. */
    static volatile Consumer<Snapshot> onChange = s -> { };
    private static final HlsEngine INSTANCE = new HlsEngine();

    public static HlsEngine get() {
        return INSTANCE;
    }

    /** True for links to an HLS playlist. */
    public static boolean isHls(String url) {
        if (url == null) return false;
        String path = url.toLowerCase(Locale.US);
        int q = path.indexOf('?');
        if (q >= 0) path = path.substring(0, q);
        return path.startsWith("http") && path.endsWith(".m3u8");
    }

    /** HLS playlists and DASH manifests. */
    public static boolean isStream(String url) {
        return isHls(url) || DashManifest.isDash(url);
    }

    /** HLS/DASH ids are 200001–299999. DirectFetch starts at 300000. */
    public static boolean owns(int id) {
        return id > ID_BASE && id < 300000;
    }

    public static final class Snapshot {
        public int id;
        public String url;
        public String path;
        public String name;
        public long downloaded;
        public long total;
        public double speed;
        public int status; // 0 queued, 1 downloading, 2 paused, 3 completed, 4 error
        public String error;
    }

    private static final class Job {
        final Snapshot s = new Snapshot();
        volatile boolean stop;
        Thread thread;
        long speedMark;
        long speedAt;
    }

    private final Map<Integer, Job> jobs = new LinkedHashMap<>();
    private int nextId = ID_BASE;

    private HlsEngine() {}

    /** `url` is a playlist, a DASH manifest or a YouTube video page. */
    public int add(String url, File dest) {
        Job job = job(url, dest, 0);
        start(job);
        return job.s.id;
    }

    /** Lists a download from an earlier run of the app without starting it (paused or finished). */
    public int addStopped(String url, File dest, int status) {
        Job job = job(url, dest, status);
        if (status == 3) job.s.downloaded = job.s.total = dest.length();
        return job.s.id;
    }

    private synchronized Job job(String url, File dest, int status) {
        Job job = new Job();
        job.s.id = ++nextId;
        job.s.url = url;
        job.s.path = dest.getAbsolutePath();
        job.s.name = dest.getName();
        job.s.status = status;
        jobs.put(job.s.id, job);
        return job;
    }

    /** Downloads it again from the beginning. */
    public synchronized void restart(int id) {
        Job j = jobs.get(id);
        if (j == null) return;
        j.stop = true;
        start(j);
    }

    /** Takes finished downloads off the list; their files stay. */
    public synchronized void clearCompleted() {
        jobs.values().removeIf(j -> j.s.status == 3);
    }

    private void start(Job job) {
        Thread before = job.thread;
        job.s.status = 1;
        job.s.error = null;
        job.thread = new Thread(() -> {
            try {
                // Resumed right after a pause: two runs must never write one file.
                if (before != null) before.join();
            } catch (InterruptedException e) {
                return;
            }
            if (job.s.status != 1 || job.thread != Thread.currentThread()) return; // paused or restarted while waiting
            job.stop = false;
            job.s.downloaded = 0;
            run(job);
            if (!job.stop) onChange.accept(job.s);
        }, "hls-" + job.s.id);
        job.thread.start();
        onChange.accept(job.s);
    }

    public synchronized void pause(int id) {
        Job j = jobs.get(id);
        if (j != null) pause(j);
    }

    private void pause(Job j) {
        if (j.s.status != 1) return;
        j.stop = true;
        j.s.status = 2;
        onChange.accept(j.s);
    }

    public synchronized void resume(int id) {
        Job j = jobs.get(id);
        if (j != null && (j.s.status == 2 || j.s.status == 4)) start(j);
    }

    public synchronized void pauseAll() {
        for (Job j : jobs.values()) pause(j);
    }

    public synchronized void resumeAll() {
        List<Integer> ids = new ArrayList<>();
        for (Job j : jobs.values()) {
            if (j.s.status == 2) ids.add(j.s.id);
        }
        for (int id : ids) resume(id);
    }

    public synchronized void remove(int id, boolean deleteFile) {
        Job j = jobs.remove(id);
        if (j == null) return;
        j.stop = true;
        if (deleteFile && j.s.path != null) {
            //noinspection ResultOfMethodCallIgnored
            new File(j.s.path).delete();
            //noinspection ResultOfMethodCallIgnored
            new File(j.s.path + ".part").delete();
            //noinspection ResultOfMethodCallIgnored
            new File(j.s.path + ".video.part").delete();
            //noinspection ResultOfMethodCallIgnored
            new File(j.s.path + ".audio.part").delete();
        }
    }

    /** Drops every job for this address (id can be wrong after a mis-route). */
    public synchronized void removeUrl(String url, boolean deleteFile) {
        if (url == null || url.isEmpty()) return;
        List<Integer> ids = new ArrayList<>();
        for (Job j : jobs.values()) {
            if (url.equals(j.s.url)) ids.add(j.s.id);
        }
        for (int id : ids) remove(id, deleteFile);
    }

    public synchronized List<Snapshot> snapshots() {
        List<Snapshot> out = new ArrayList<>();
        long now = System.currentTimeMillis();
        for (Job j : jobs.values()) {
            if (j.s.status == 1 && now - j.speedAt >= 1000) {
                long d = j.s.downloaded;
                j.s.speed = j.speedAt == 0 ? 0 : (d - j.speedMark) * 1000.0 / (now - j.speedAt);
                j.speedMark = d;
                j.speedAt = now;
            } else if (j.s.status != 1) {
                j.s.speed = 0;
            }
            out.add(j.s);
        }
        return out;
    }

    // ---- download ------------------------------------------------------------------

    private void run(Job job) {
        if (DashManifest.isDash(job.s.url)) {
            runDash(job);
            return;
        }
        File out = new File(job.s.path);
        File temp = new File(job.s.path + ".part");
        File audioPart = new File(job.s.path + ".audio.part");
        try {
            String playlistUrl = job.s.url;
            if (YoutubeHelper.isWatchUrl(playlistUrl)) {
                // Asked every time: the playlist address stops working after some hours.
                YoutubeHelper.Video v = YoutubeHelper.resolve(playlistUrl);
                playlistUrl = v.playlist;
                if (job.s.name.startsWith("YouTube video")) {
                    out = DirectFetch.freeName(new File(out.getParentFile(), LinkFinder.safeName(v.title) + ".mp4"));
                    job.s.path = out.getAbsolutePath();
                    job.s.name = out.getName();
                    temp = new File(job.s.path + ".part");
                    audioPart = new File(job.s.path + ".audio.part");
                    onChange.accept(job.s);
                }
            }
            String text = new String(fetch(playlistUrl), "UTF-8");
            HlsPlaylist.Choice choice = HlsPlaylist.choose(playlistUrl, text);
            if (choice != null) {
                playlistUrl = choice.video;
                text = new String(fetch(playlistUrl), "UTF-8");
            }
            List<HlsPlaylist.Segment> video = HlsPlaylist.segments(playlistUrl, text);
            // Many sites (YouTube too) keep the sound in a playlist of its own.
            List<HlsPlaylist.Segment> audio = new ArrayList<>();
            if (choice != null && choice.audio != null && !choice.audio.equals(choice.video)) {
                audio = HlsPlaylist.segments(choice.audio, new String(fetch(choice.audio), "UTF-8"));
            }
            int total = video.size() + audio.size();
            if (!writeSegments(job, video, temp, 0, total)) return;
            if (!audio.isEmpty() && !writeSegments(job, audio, audioPart, video.size(), total)) return;
            if (audio.isEmpty()) {
                //noinspection ResultOfMethodCallIgnored
                out.delete();
                if (!temp.renameTo(out)) throw new Exception("couldn't save " + out.getName());
            } else {
                join(job, temp, audioPart, ".ts", ".aac");
            }
            job.s.total = job.s.downloaded;
            job.s.status = 3;
        } catch (Exception e) {
            if (job.stop) return;
            Log.e(TAG, "Stream download failed", e);
            job.s.error = e.getMessage();
            job.s.status = 4;
            //noinspection ResultOfMethodCallIgnored
            temp.delete();
            //noinspection ResultOfMethodCallIgnored
            audioPart.delete();
        }
    }

    /**
     * Puts picture and sound together as one .mp4. If the phone can't, both files are kept, so
     * nothing that was downloaded is lost.
     */
    private static void join(Job job, File video, File audio, String videoExt, String audioExt) throws Exception {
        File wanted = new File(job.s.path);
        String stem = wanted.getName().replaceFirst("\\.[^.]+$", "");
        File out = new File(wanted.getParentFile(), stem + ".mp4");
        // Resumed or repeated downloads may find an older file under the new name.
        if (!out.equals(wanted)) out = DirectFetch.freeName(out);
        if (mux(video, audio, out)) {
            //noinspection ResultOfMethodCallIgnored
            video.delete();
            //noinspection ResultOfMethodCallIgnored
            audio.delete();
        } else {
            //noinspection ResultOfMethodCallIgnored
            out.delete();
            out = new File(wanted.getParentFile(), stem + ".video" + videoExt);
            File a = new File(wanted.getParentFile(), stem + ".audio" + audioExt);
            if (!video.renameTo(out) || !audio.renameTo(a)) throw new Exception("couldn't save the video and audio files");
        }
        job.s.path = out.getAbsolutePath();
        job.s.name = out.getName();
    }

    /**
     * Fetches segments in parallel and writes them in order to `file`. `doneBefore` and
     * `totalCount` let two tracks share one progress estimate. False when paused.
     */
    private boolean writeSegments(Job job, List<HlsPlaylist.Segment> segments, File file, int doneBefore, int totalCount) throws Exception {
        ExecutorService pool = Executors.newFixedThreadPool(PARALLEL);
        try (OutputStream os = new FileOutputStream(file)) {
            // Only the pieces being fetched are held: a long video doesn't fit in memory.
            ArrayDeque<Future<byte[]>> pending = new ArrayDeque<>();
            int next = 0;
            for (int done = 0; done < segments.size(); done++) {
                while (next < segments.size() && pending.size() < PARALLEL) {
                    final HlsPlaylist.Segment s = segments.get(next++);
                    pending.add(pool.submit(() -> fetchWithRetry(s)));
                }
                if (job.stop) return false;
                byte[] data = pending.remove().get();
                HlsPlaylist.Segment s = segments.get(done);
                if (s.keyUrl != null) data = decrypt(data, s);
                int skip = HlsPlaylist.id3Length(data);
                os.write(data, skip, data.length - skip);
                job.s.downloaded += data.length;
                int count = doneBefore + done + 1;
                job.s.total = job.s.downloaded / count * Math.max(totalCount, count);
            }
        } finally {
            pool.shutdownNow();
        }
        return !job.stop;
    }

    /**
     * DASH: best video and audio track, each joined into one file, then put together into
     * one .mp4 with MediaMuxer. If that fails the two files are kept (.video.mp4 / .audio.m4a).
     */
    private void runDash(Job job) {
        File out = new File(job.s.path);
        File videoPart = new File(job.s.path + ".video.part");
        File audioPart = new File(job.s.path + ".audio.part");
        try {
            DashManifest plan = DashManifest.parse(job.s.url, new String(fetch(job.s.url), "UTF-8"));
            int total = plan.video.size() + plan.audio.size();
            if (!plan.video.isEmpty() && !writeSegments(job, whole(plan.video), videoPart, 0, total)) return;
            if (!plan.audio.isEmpty() && !writeSegments(job, whole(plan.audio), audioPart, plan.video.size(), total)) return;
            if (plan.video.isEmpty() || plan.audio.isEmpty()) {
                File only = plan.video.isEmpty() ? audioPart : videoPart;
                //noinspection ResultOfMethodCallIgnored
                out.delete();
                if (!only.renameTo(out)) throw new Exception("couldn't save " + out.getName());
            } else {
                join(job, videoPart, audioPart, ".mp4", ".m4a");
            }
            job.s.total = job.s.downloaded;
            job.s.status = 3;
        } catch (Exception e) {
            if (job.stop) return;
            Log.e(TAG, "DASH download failed", e);
            job.s.error = e.getMessage();
            job.s.status = 4;
            //noinspection ResultOfMethodCallIgnored
            videoPart.delete();
            //noinspection ResultOfMethodCallIgnored
            audioPart.delete();
        }
    }

    private static List<HlsPlaylist.Segment> whole(List<String> urls) {
        List<HlsPlaylist.Segment> out = new ArrayList<>();
        for (String u : urls) out.add(new HlsPlaylist.Segment(u));
        return out;
    }

    /** Copies the video track of one file and the audio track of another into one MP4. */
    static boolean mux(File video, File audio, File out) {
        MediaExtractor v = new MediaExtractor();
        MediaExtractor a = new MediaExtractor();
        MediaMuxer muxer = null;
        boolean started = false;
        try {
            v.setDataSource(video.getAbsolutePath());
            a.setDataSource(audio.getAbsolutePath());
            int vt = track(v, "video/");
            int at = track(a, "audio/");
            if (vt < 0 || at < 0) return false;
            v.selectTrack(vt);
            a.selectTrack(at);
            muxer = new MediaMuxer(out.getAbsolutePath(), MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            int mv = muxer.addTrack(v.getTrackFormat(vt));
            int ma = muxer.addTrack(a.getTrackFormat(at));
            muxer.start();
            started = true;
            copySamples(v, muxer, mv);
            copySamples(a, muxer, ma);
            return true;
        } catch (Exception e) {
            Log.w(TAG, "Joining video and audio failed", e);
            return false;
        } finally {
            try {
                if (muxer != null) {
                    if (started) muxer.stop();
                    muxer.release();
                }
            } catch (Exception ignored) {
                // a failed mux leaves a broken file; the caller keeps the parts
            }
            v.release();
            a.release();
        }
    }

    private static int track(MediaExtractor ex, String prefix) {
        for (int i = 0; i < ex.getTrackCount(); i++) {
            String mime = ex.getTrackFormat(i).getString(MediaFormat.KEY_MIME);
            if (mime != null && mime.startsWith(prefix)) return i;
        }
        return -1;
    }

    private static void copySamples(MediaExtractor ex, MediaMuxer muxer, int track) {
        ByteBuffer buf = ByteBuffer.allocate(4 * 1024 * 1024);
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        int size;
        // Streams rarely start at zero, and picture and sound may start at different values.
        long first = ex.getSampleTime();
        while ((size = ex.readSampleData(buf, 0)) >= 0) {
            info.offset = 0;
            info.size = size;
            info.presentationTimeUs = Math.max(0, ex.getSampleTime() - first);
            info.flags = (ex.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0
                    ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0;
            muxer.writeSampleData(track, buf, info);
            ex.advance();
        }
    }

    private static byte[] fetchWithRetry(HlsPlaylist.Segment s) throws Exception {
        Exception last = null;
        for (int i = 0; i < 3; i++) {
            try {
                return fetch(s.url, s.offset, s.length);
            } catch (Exception e) {
                last = e;
                Thread.sleep(500L * (i + 1));
            }
        }
        throw last;
    }

    private static byte[] fetch(String url) throws Exception {
        return fetch(url, 0, -1);
    }

    /** A whole address, or `length` bytes from `offset` when length isn't -1. */
    private static byte[] fetch(String url, long offset, long length) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setRequestProperty("User-Agent", UA);
        String page = DirectFetch.pageOf(url);
        if (page != null) c.setRequestProperty("Referer", page);
        String cookie = DirectFetch.cookies.apply(url);
        if (cookie != null && !cookie.isEmpty()) c.setRequestProperty("Cookie", cookie);
        if (length >= 0) c.setRequestProperty("Range", "bytes=" + offset + "-" + (offset + length - 1));
        c.setConnectTimeout(15000);
        c.setReadTimeout(30000);
        int code = c.getResponseCode();
        if (code < 200 || code >= 300) throw new Exception("HTTP " + code + " for " + url);
        if (length >= 0) {
            String range = c.getHeaderField("Content-Range");
            if (code != 206 || range == null || !range.startsWith("bytes " + offset + "-" + (offset + length - 1) + "/")) {
                throw new Exception("the server didn't send the part that was asked for");
            }
        }
        long expected = c.getHeaderField("Content-Encoding") == null ? c.getContentLengthLong() : -1;
        try (InputStream in = c.getInputStream(); ByteArrayOutputStream buf = new ByteArrayOutputStream()) {
            byte[] b = new byte[64 * 1024];
            int n;
            while ((n = in.read(b)) > 0) buf.write(b, 0, n);
            if (length >= 0) expected = length;
            if (expected >= 0 && buf.size() != expected) throw new Exception("part of the stream arrived incomplete");
            return buf.toByteArray();
        } finally {
            c.disconnect();
        }
    }

    private final Map<String, byte[]> keyCache = new HashMap<>();

    private byte[] decrypt(byte[] data, HlsPlaylist.Segment s) throws Exception {
        byte[] k;
        synchronized (keyCache) {
            k = keyCache.get(s.keyUrl);
            if (k == null) {
                k = fetch(s.keyUrl);
                keyCache.put(s.keyUrl, k);
            }
        }
        byte[] iv = new byte[16];
        if (s.iv != null) {
            String hex = s.iv.length() > 32 ? s.iv.substring(s.iv.length() - 32) : s.iv;
            hex = String.format(Locale.US, "%32s", hex).replace(' ', '0');
            for (int i = 0; i < 16; i++) iv[i] = (byte) Integer.parseInt(hex.substring(i * 2, i * 2 + 2), 16);
        } else {
            long seq = s.sequence;
            for (int i = 15; i >= 8; i--) {
                iv[i] = (byte) (seq & 0xff);
                seq >>= 8;
            }
        }
        if (data.length == 0 || data.length % 16 != 0) throw new Exception("encrypted segment has a bad length");
        Cipher c = Cipher.getInstance("AES/CBC/NoPadding");
        c.init(Cipher.DECRYPT_MODE, new SecretKeySpec(k, "AES"), new IvParameterSpec(iv));
        byte[] plain = c.doFinal(data);
        // HLS (RFC 8216) pads with PKCS#7; strip it, keeping the data if the padding looks wrong.
        int pad = plain[plain.length - 1] & 0xff;
        if (pad < 1 || pad > 16) return plain;
        for (int i = plain.length - pad; i < plain.length; i++) {
            if ((plain[i] & 0xff) != pad) return plain;
        }
        return Arrays.copyOf(plain, plain.length - pad);
    }
}
