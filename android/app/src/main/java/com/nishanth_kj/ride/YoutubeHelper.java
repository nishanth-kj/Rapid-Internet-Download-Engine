package com.nishanth_kj.ride;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONObject;

/**
 * Finds the stream playlist of a YouTube video. The separate file addresses YouTube also lists
 * stop answering after about a minute of video, so only the playlist gives the whole video;
 * {@link HlsEngine} downloads it and joins picture and sound.
 */
public final class YoutubeHelper {
    private YoutubeHelper() {}

    private static final String UA =
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
    private static final Pattern VIDEO_ID = Pattern.compile("(?:[?&]v=|/embed/|/shorts/|/live/|youtu\\.be/)([A-Za-z0-9_-]{11})(?![A-Za-z0-9_-])");
    private static final Pattern VISITOR = Pattern.compile("\"visitorData\":\"([^\"]+)\"");

    public static final class Video {
        public String title;
        public String playlist;
    }

    public static boolean isWatchUrl(String url) {
        return isVideoHost(url) && videoId(url) != null;
    }

    public static boolean isVideoHost(String url) {
        if (url == null) return false;
        try {
            String host = new URL(url).getHost().toLowerCase(Locale.US);
            for (String site : new String[]{"youtu.be", "youtube.com", "youtube-nocookie.com"}) {
                if (host.equals(site) || host.endsWith("." + site)) return true;
            }
        } catch (Exception ignored) {
            // not an address
        }
        return false;
    }

    /** 11-character video id from a watch / shorts / youtu.be address, or null. */
    public static String videoId(String url) {
        if (url == null) return null;
        Matcher m = VIDEO_ID.matcher(url);
        return m.find() ? m.group(1) : null;
    }

    /** Off the main thread. The exception's message says why there is nothing to download. */
    public static Video resolve(String watchUrl) throws Exception {
        String id = videoId(watchUrl);
        if (id == null) throw new Exception("This isn't a YouTube video link");
        String page = request("https://www.youtube.com/watch?v=" + id, null, null);
        Matcher m = VISITOR.matcher(page);
        String visitor = m.find() ? m.group(1) : null;
        return parse(request("https://www.youtube.com/youtubei/v1/player?prettyPrint=false", body(id, visitor), visitor));
    }

    private static String body(String id, String visitor) throws Exception {
        JSONObject client = new JSONObject()
                .put("clientName", "VISIONOS")
                .put("clientVersion", "1.02")
                .put("deviceMake", "Apple")
                .put("deviceModel", "RealityDevice17,1")
                .put("osName", "visionOS")
                .put("osVersion", "26.5.23O471")
                .put("hl", "en");
        if (visitor != null) client.put("visitorData", visitor);
        return new JSONObject()
                .put("context", new JSONObject().put("client", client))
                .put("videoId", id)
                .put("contentCheckOk", true)
                .put("racyCheckOk", true)
                .toString();
    }

    /** Reads the player's answer. */
    static Video parse(String json) throws Exception {
        JSONObject d = new JSONObject(json);
        JSONObject state = d.optJSONObject("playabilityStatus");
        String status = state == null ? "" : state.optString("status");
        if (!"OK".equals(status)) {
            String reason = state == null ? "" : state.optString("reason");
            throw new Exception("YouTube says: " + (reason.isEmpty() ? "this video can't be played" : reason));
        }
        JSONObject details = d.optJSONObject("videoDetails");
        if (details != null && details.optBoolean("isLive")) throw new Exception("This is live now; download it after it ends");
        JSONObject streams = d.optJSONObject("streamingData");
        String playlist = streams == null ? "" : streams.optString("hlsManifestUrl");
        if (playlist.isEmpty()) throw new Exception("YouTube didn't offer this video in a form that can be saved");
        Video v = new Video();
        v.playlist = playlist;
        v.title = details == null ? "" : details.optString("title").trim();
        if (v.title.isEmpty()) v.title = "YouTube video";
        return v;
    }

    private static String request(String url, String body, String visitor) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(15_000);
        c.setReadTimeout(20_000);
        c.setRequestProperty("User-Agent", UA);
        c.setRequestProperty("Accept-Language", "en-US,en;q=0.9");
        if (visitor != null) c.setRequestProperty("X-Goog-Visitor-Id", visitor);
        if (body != null) {
            byte[] data = body.getBytes(StandardCharsets.UTF_8);
            c.setRequestMethod("POST");
            c.setDoOutput(true);
            c.setRequestProperty("Content-Type", "application/json");
            c.setRequestProperty("Origin", "https://www.youtube.com");
            c.setFixedLengthStreamingMode(data.length);
            try (OutputStream os = c.getOutputStream()) {
                os.write(data);
            }
        }
        try {
            int code = c.getResponseCode();
            if (code != 200) throw new Exception("YouTube answered HTTP " + code);
            try (InputStream in = c.getInputStream(); ByteArrayOutputStream out = new ByteArrayOutputStream()) {
                byte[] buf = new byte[16 * 1024];
                int n;
                while ((n = in.read(buf)) > 0 && out.size() < 8_000_000) out.write(buf, 0, n);
                return out.toString("UTF-8");
            }
        } finally {
            c.disconnect();
        }
    }
}
