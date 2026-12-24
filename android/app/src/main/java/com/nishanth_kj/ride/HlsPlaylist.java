package com.nishanth_kj.ride;

import java.net.URL;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Reads HLS playlists (.m3u8). Plain Java, so it is tested on a PC. */
public final class HlsPlaylist {
    private HlsPlaylist() {}

    /** One piece of a stream: a whole address, or a byte range of it. */
    public static final class Segment {
        public final String url;
        /** First byte and length; length -1 = the whole address. */
        public final long offset;
        public final long length;
        /** AES-128 key address, or null when the piece isn't encrypted. */
        public final String keyUrl;
        /** IV as hex, or null to use the sequence number. */
        public final String iv;
        public final long sequence;

        Segment(String url, long offset, long length, String keyUrl, String iv, long sequence) {
            this.url = url;
            this.offset = offset;
            this.length = length;
            this.keyUrl = keyUrl;
            this.iv = iv;
            this.sequence = sequence;
        }

        Segment(String url) {
            this(url, 0, -1, null, null, 0);
        }
    }

    /** What to download from a master playlist: the picture, and the sound when it is separate. */
    public static final class Choice {
        public final String video;
        /** null when the sound is inside the video. */
        public final String audio;

        Choice(String video, String audio) {
            this.video = video;
            this.audio = audio;
        }
    }

    private static final Pattern ATTR = Pattern.compile("(?<![A-Z0-9-])([A-Z0-9-]++)=(\"[^\"]*+\"|[^,]*+)");

    static Map<String, String> attributes(String line) {
        Map<String, String> out = new HashMap<>();
        Matcher m = ATTR.matcher(line.substring(line.indexOf(':') + 1));
        while (m.find()) {
            String v = m.group(2);
            out.put(m.group(1), v.startsWith("\"") ? v.substring(1, v.length() - 1) : v.trim());
        }
        return out;
    }

    private static long number(String s) {
        try {
            return s == null ? 0 : Long.parseLong(s.trim());
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    /**
     * The best picture and its sound, or null when the text is a media playlist. H.264/H.265 is
     * preferred: a phone can put those into an .mp4, unlike VP9 and AV1 on many versions.
     */
    public static Choice choose(String base, String text) throws Exception {
        URL from = new URL(base);
        Map<String, String> sound = new HashMap<>();
        for (String raw : text.split("\n")) {
            String line = raw.trim();
            if (!line.startsWith("#EXT-X-MEDIA:")) continue;
            Map<String, String> a = attributes(line);
            // Without an address, this sound is already inside the video.
            if (!"AUDIO".equals(a.get("TYPE")) || a.get("URI") == null) continue;
            String group = a.get("GROUP-ID");
            if (!sound.containsKey(group) || "YES".equals(a.get("DEFAULT"))) sound.put(group, new URL(from, a.get("URI")).toString());
        }
        Map<String, String> variant = null;
        Choice best = null;
        long[] bestRank = null;
        for (String raw : text.split("\n")) {
            String line = raw.trim();
            if (line.startsWith("#EXT-X-STREAM-INF:")) {
                variant = attributes(line);
            } else if (!line.isEmpty() && !line.startsWith("#") && variant != null) {
                String codecs = variant.get("CODECS") == null ? "" : variant.get("CODECS").toLowerCase(Locale.US);
                boolean common = !(codecs.contains("vp09") || codecs.contains("vp9") || codecs.contains("av01"));
                String size = variant.get("RESOLUTION");
                long height = size == null ? 0 : number(size.substring(size.indexOf('x') + 1));
                long[] rank = {common ? 1 : 0, height, number(variant.get("BANDWIDTH"))};
                if (bestRank == null || higher(rank, bestRank)) {
                    bestRank = rank;
                    best = new Choice(new URL(from, line).toString(), sound.get(variant.get("AUDIO")));
                }
                variant = null;
            }
        }
        return best;
    }

    private static boolean higher(long[] a, long[] b) {
        for (int i = 0; i < a.length; i++) if (a[i] != b[i]) return a[i] > b[i];
        return false;
    }

    /** "length@offset"; without an offset it continues after the previous range. */
    private static long[] range(String text, long next) {
        int at = text.indexOf('@');
        long length = number(at < 0 ? text : text.substring(0, at));
        return new long[]{at < 0 ? next : number(text.substring(at + 1)), length};
    }

    /** The init section (if any) followed by the segments, in order. */
    public static List<Segment> segments(String base, String text) throws Exception {
        if (!text.trim().startsWith("#EXTM3U")) throw new Exception("not a stream playlist");
        URL from = new URL(base);
        List<Segment> out = new ArrayList<>();
        String keyUrl = null, iv = null, map = null;
        long sequence = 0, next = 0;
        long[] range = null;
        int media = 0;
        for (String raw : text.split("\n")) {
            String line = raw.trim();
            if (line.startsWith("#EXT-X-MEDIA-SEQUENCE:")) {
                sequence = number(line.substring(22));
            } else if (line.startsWith("#EXT-X-KEY:")) {
                Map<String, String> a = attributes(line);
                String method = a.get("METHOD");
                if ("NONE".equals(method)) {
                    keyUrl = null;
                } else if ("AES-128".equals(method) && a.get("URI") != null) {
                    keyUrl = new URL(from, a.get("URI")).toString();
                    iv = a.get("IV") == null ? null : a.get("IV").replaceFirst("^0[xX]", "");
                } else {
                    throw new Exception("this stream is protected (" + method + "); only AES-128 encryption is supported (DRM isn't)");
                }
            } else if (line.startsWith("#EXT-X-MAP:")) {
                Map<String, String> a = attributes(line);
                if (a.get("URI") == null || line.equals(map)) continue;
                map = line;
                long[] r = a.get("BYTERANGE") == null ? new long[]{0, -1} : range(a.get("BYTERANGE"), 0);
                out.add(new Segment(new URL(from, a.get("URI")).toString(), r[0], r[1], null, null, 0));
            } else if (line.startsWith("#EXT-X-BYTERANGE:")) {
                range = range(line.substring(17), next);
            } else if (!line.isEmpty() && !line.startsWith("#")) {
                String url = new URL(from, line).toString();
                if (range == null) {
                    out.add(new Segment(url, 0, -1, keyUrl, iv, sequence));
                } else {
                    out.add(new Segment(url, range[0], range[1], keyUrl, iv, sequence));
                    next = range[0] + range[1];
                    range = null;
                }
                sequence++;
                media++;
            }
        }
        if (media == 0) throw new Exception("the playlist has no segments");
        return out;
    }

    /** Where the sound starts: packed audio segments each begin with an ID3 tag players don't expect mid-file. */
    public static int id3Length(byte[] d) {
        if (d.length < 10 || d[0] != 'I' || d[1] != 'D' || d[2] != '3') return 0;
        int size = (d[6] & 0x7f) << 21 | (d[7] & 0x7f) << 14 | (d[8] & 0x7f) << 7 | (d[9] & 0x7f);
        int end = 10 + size + ((d[5] & 0x10) != 0 ? 10 : 0);
        return end <= d.length ? end : 0;
    }
}
