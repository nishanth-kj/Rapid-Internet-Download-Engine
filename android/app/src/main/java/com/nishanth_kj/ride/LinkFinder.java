package com.nishanth_kj.ride;

import java.net.URL;
import java.net.URLDecoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.TreeSet;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Finds links: in pasted text of any kind, and in a web page's HTML. The same rules as the
 * desktop app's core/src/utils/page_links.rs. No Android classes, so it is tested on a PC.
 */
public final class LinkFinder {
    private LinkFinder() {}

    /** What a web page offers for download. */
    public static final class PageLinks {
        public String title = "";
        /** Addresses that name a file, a stream playlist, or are magnets. */
        public final List<String> files = new ArrayList<>();
        /** Links that look like downloads but don't name a file ("/download?id=5"); ask the server. */
        public final List<String> maybe = new ArrayList<>();
        /** Videos on sites with their own player (YouTube, Vimeo, …), embedded or linked. */
        public final List<String> videos = new ArrayList<>();
        /** Other pages shown inside this one; players and download boxes often live there. */
        public final List<String> frames = new ArrayList<>();
    }

    private static final Set<String> VIDEO = set("mp4 mkv webm avi mov m4v flv ts m3u8 mpeg mpg wmv 3gp m3u mpd f4v ogv ogm rmvb vob m2ts mts divx");
    private static final Set<String> AUDIO = set("mp3 m4a aac wav flac ogg opus wma oga mka ape mid midi aiff alac amr");
    private static final Set<String> IMAGE = set("jpg jpeg png gif webp bmp svg ico avif heic tif tiff psd raw");
    private static final Set<String> SUBTITLE = set("srt vtt ass ssa sub");
    private static final Set<String> DOCUMENT = set("pdf doc docx xls xlsx ppt pptx txt rtf csv epub odt ods odp mobi azw3 cbz cbr djvu nfo md ps");
    private static final Set<String> COMPRESSED = set("zip rar 7z tar gz bz2 xz tgz zst lz4 lzma cab iso img zipx arj lzh z tbz2 txz");
    private static final Set<String> PROGRAM = set("apk xapk apks aab obb exe msi msix appx dmg pkg deb rpm jar appimage ipa vsix crx xpi whl bat sh run");
    private static final Set<String> MORE = set("torrent bin sfv patch ttf otf woff woff2 stl step dwg sql db sqlite json xml ics vcf gpx kml ova vhd vmdk qcow2");
    /** Page furniture: never worth listing when a page merely loads it. */
    private static final Set<String> FURNITURE = set("ico svg woff woff2 ttf otf json xml vtt");

    private static final String LINK_CHARS = "[^\\s\"'<>`\\{\\}|\\^\\\\]+";
    private static final Pattern LINK = Pattern.compile("(?:https?://|magnet:\\?|\\bwww\\.)" + LINK_CHARS, Pattern.CASE_INSENSITIVE);
    private static final Pattern BARE_FILE = Pattern.compile("(?:^|[\\s\"'(<>,;])((?:[a-z0-9-]+\\.)+[a-z]{2,}(?::\\d+)?/" + LINK_CHARS + ")", Pattern.CASE_INSENSITIVE);
    // Possessive (*+): a long or broken tag must not blow the stack or take forever.
    private static final Pattern TAG = Pattern.compile("<([a-z][a-z0-9]*)\\b((?:[^<>\"']++|\"[^\"]*+\"|'[^']*+')*+)>", Pattern.CASE_INSENSITIVE);
    private static final Pattern ATTR = Pattern.compile("([a-z][\\w:-]*+)\\s*+(?:=\\s*+(?:\"([^\"]*+)\"|'([^']*+)'|([^\\s\"'>]++)))?", Pattern.CASE_INSENSITIVE);
    private static final Pattern TITLE = Pattern.compile("<title[^<>]*+>([^<]*+)</title>", Pattern.CASE_INSENSITIVE);
    private static final Pattern DOWNLOAD_WORD = Pattern.compile(
            "(?:^|[/?&=._-])(?:downloads?|dl|getfile|get-file|attachments?|file_?id)(?:$|[/?&=._-])", Pattern.CASE_INSENSITIVE);
    /** Single videos only: a site's other pages (profiles, search) are not videos. */
    private static final Pattern VIDEO_PAGE = Pattern.compile("^https?://(?:[a-z0-9-]+\\.)*(?:"
            + "youtube(?:-nocookie)?\\.com/(?:watch\\?(?:.*&)?v=|shorts/|live/|embed/)[\\w-]{6}"
            + "|youtu\\.be/[\\w-]{6}"
            + "|vimeo\\.com/(?:.*/)?\\d{5}"
            + "|dailymotion\\.com/(?:embed/)?video/\\w"
            + "|twitch\\.tv/(?:videos/\\d|.+/clip/\\w)"
            + "|tiktok\\.com/@[^/]+/video/\\d"
            + "|streamable\\.com/[a-z0-9]{4}"
            + "|rumble\\.com/(?:embed/)?v[a-z0-9]{4}"
            + "|bilibili\\.com/video/\\w)", Pattern.CASE_INSENSITIVE);

    private static Set<String> set(String words) {
        return new HashSet<>(Arrays.asList(words.split(" ")));
    }

    private static void push(List<String> list, String link) {
        if (link != null && !link.isEmpty() && !list.contains(link)) list.add(link);
    }

    public static boolean isSingleVideo(String url) {
        return url != null && VIDEO_PAGE.matcher(url).find();
    }

    private static boolean isMagnet(String s) {
        return s.regionMatches(true, 0, "magnet:?", 0, 8);
    }

    /** {@code &amp;} in HTML, {@code \/} and {@code \u0026} in scripts. */
    private static String unescape(String text) {
        String s = text.replace("\\/", "/");
        String[][] pairs = {{"\\u002F", "/"}, {"\\u002f", "/"}, {"\\u0026", "&"}, {"\\u003D", "="}, {"\\u003d", "="},
                {"&amp;", "&"}, {"&#38;", "&"}, {"&#x26;", "&"}, {"&quot;", "\""}, {"&#34;", "\""}, {"&#39;", "'"}, {"&#x27;", "'"}, {"&apos;", "'"}};
        for (String[] p : pairs) s = s.replace(p[0], p[1]);
        return s;
    }

    private static int count(String s, char c) {
        int n = 0;
        for (int i = 0; i < s.length(); i++) if (s.charAt(i) == c) n++;
        return n;
    }

    /** Drops what belongs to the sentence around a link: "(see https://a.b/c)." -> "https://a.b/c". */
    private static String trimEnd(String link) {
        // Forum markup: "[url=https://a.b/c]text[/url]" ends at the "]" that nothing opened.
        int open = 0;
        for (int i = 0; i < link.length(); i++) {
            char c = link.charAt(i);
            if (c == '[') open++;
            else if (c == ']' && --open < 0) {
                link = link.substring(0, i);
                break;
            }
        }
        while (!link.isEmpty()) {
            char last = link.charAt(link.length() - 1);
            boolean unmatched = (last == ')' && count(link, ')') > count(link, '('))
                    || (last == ']' && count(link, ']') > count(link, '['));
            if (".,;:!?*([".indexOf(last) < 0 && !unmatched) break;
            link = link.substring(0, link.length() - 1);
        }
        return link;
    }

    /**
     * "https://a/1.ziphttps://b/2.zip" is two links pasted without a space. After '/', '=' and
     * the like, a second address is part of the first ("…/web/2020/https://site.example").
     */
    private static List<String> splitGlued(String link) {
        String lower = link.toLowerCase(Locale.US);
        TreeSet<Integer> cuts = new TreeSet<>();
        cuts.add(0);
        for (String scheme : new String[]{"http://", "https://", "magnet:?"}) {
            for (int i = lower.indexOf(scheme, 1); i > 0; i = lower.indexOf(scheme, i + 1)) {
                char before = lower.charAt(i - 1);
                if ((before >= 'a' && before <= 'z') || (before >= '0' && before <= '9')) cuts.add(i);
            }
        }
        List<String> out = new ArrayList<>();
        Integer from = 0;
        while (from != null) {
            Integer next = cuts.higher(from);
            out.add(next == null ? link.substring(from) : link.substring(from, next));
            from = next;
        }
        return out;
    }

    private static URL parse(String url) {
        try {
            URL u = new URL(url);
            boolean web = "http".equalsIgnoreCase(u.getProtocol()) || "https".equalsIgnoreCase(u.getProtocol());
            return web && u.getHost() != null && !u.getHost().isEmpty() ? u : null;
        } catch (Exception e) {
            return null;
        }
    }

    /** The real address behind the "you are leaving" links of Google, YouTube, Facebook and others. */
    public static String unwrapRedirect(String link) {
        URL u = parse(link);
        if (u == null || u.getQuery() == null) return link;
        String host = u.getHost().toLowerCase(Locale.US);
        if (host.startsWith("www.")) host = host.substring(4);
        String path = u.getPath();
        boolean wrapper = (host.equals("google.com") && path.equals("/url"))
                || (host.equals("youtube.com") && path.equals("/redirect"))
                || host.equals("l.facebook.com") || host.equals("lm.facebook.com") || host.equals("l.instagram.com")
                || host.equals("out.reddit.com")
                || (host.equals("duckduckgo.com") && path.equals("/l/"))
                || (host.equals("steamcommunity.com") && path.equals("/linkfilter/"));
        if (!wrapper) return link;
        for (String pair : u.getQuery().split("&")) {
            int eq = pair.indexOf('=');
            if (eq < 0) continue;
            String value = decode(pair.substring(eq + 1));
            if (value.startsWith("http://") || value.startsWith("https://")) return value;
        }
        return link;
    }

    private static String decode(String s) {
        try {
            return URLDecoder.decode(s, "UTF-8");
        } catch (Exception e) {
            return s;
        }
    }

    /**
     * Every link in pasted text: one per line, inside sentences, HTML, JSON or forum posts, glued
     * together, "hxxp://" and "www." forms, and bare "site.example/file.zip" addresses.
     */
    public static List<String> findLinks(String text) {
        List<String> out = new ArrayList<>();
        if (text == null || text.isEmpty()) return out;
        String clean = unescape(text).replace("hxxp://", "http://").replace("hxxps://", "https://").replace("[.]", ".");
        List<Integer> at = new ArrayList<>();
        List<String> found = new ArrayList<>();
        Matcher m = LINK.matcher(clean);
        while (m.find()) {
            String hit = m.group();
            // "https://www.site" is found from its start; skip a "www." inside a longer word or path.
            if (hit.regionMatches(true, 0, "www.", 0, 4)) {
                if (m.start() > 0 && "/.@-".indexOf(clean.charAt(m.start() - 1)) >= 0) continue;
                String l = trimEnd(hit);
                if (l.indexOf('.', 4) > 0) {
                    at.add(m.start());
                    found.add("https://" + l);
                }
                continue;
            }
            for (String part : splitGlued(hit)) {
                at.add(m.start());
                found.add(trimEnd(part));
            }
        }
        m = BARE_FILE.matcher(clean);
        while (m.find()) {
            String l = "https://" + trimEnd(m.group(1));
            if (!m.group(1).regionMatches(true, 0, "www.", 0, 4) && namesAFile(l)) {
                // Keep the order of the text; links found at the same place keep theirs.
                int i = 0;
                while (i < at.size() && at.get(i) <= m.start(1)) i++;
                at.add(i, m.start(1));
                found.add(i, l);
            }
        }
        for (String l : found) {
            if ((isMagnet(l) && l.length() > 8) || parse(l) != null) push(out, unwrapRedirect(l));
        }
        return out;
    }

    /** The last part of the address's path, decoded; "" when there is none. */
    public static String fileName(String url) {
        URL u = parse(url);
        if (u == null) return "";
        String path = u.getPath();
        return decode(path.substring(path.lastIndexOf('/') + 1).replace("+", "%2B"));
    }

    static String extension(String name) {
        int dot = name.lastIndexOf('.');
        return dot < 0 ? "" : name.substring(dot + 1).toLowerCase(Locale.US);
    }

    /** video, audio, image, subtitle, document, compressed, program, torrent or other. */
    public static String typeOfName(String name) {
        String ext = extension(name);
        if (ext.equals("torrent")) return "torrent";
        if (VIDEO.contains(ext)) return "video";
        if (AUDIO.contains(ext)) return "audio";
        if (IMAGE.contains(ext)) return "image";
        if (SUBTITLE.contains(ext)) return "subtitle";
        if (DOCUMENT.contains(ext)) return "document";
        // "x.7z.001" and "x.r05" are parts of an archive.
        if (COMPRESSED.contains(ext) || ext.matches("\\d{3}|[rz]\\d{2}")) return "compressed";
        if (PROGRAM.contains(ext)) return "program";
        return "other";
    }

    public static String typeOf(String url) {
        if (url == null) return "other";
        if (isMagnet(url)) return "torrent";
        if (isSingleVideo(url)) return "video";
        return typeOfName(fileName(url));
    }

    /** True when the address ends in a file name of a type worth downloading. */
    public static boolean namesAFile(String url) {
        String name = fileName(url);
        return name.indexOf('.') >= 0 && (MORE.contains(extension(name)) || !typeOfName(name).equals("other"));
    }

    /** Cuts these characters off the end. (A pattern like ",+$" takes minutes on a hostile page.) */
    private static String withoutEnd(String s, String chars) {
        int end = s.length();
        while (end > 0 && chars.indexOf(s.charAt(end - 1)) >= 0) end--;
        return s.substring(0, end);
    }

    /** The largest picture of a srcset ("a.jpg 480w, b.jpg 1080w"). */
    private static String largestOfSrcset(String srcset) {
        String best = null;
        double bestSize = -1;
        for (String c : srcset.split(",\\s+")) {
            String[] p = withoutEnd(c.trim(), ",").split("\\s+");
            if (p[0].isEmpty()) continue;
            double size = 1;
            try {
                if (p.length > 1) size = Double.parseDouble(withoutEnd(p[1], "wxh"));
            } catch (NumberFormatException e) {
                size = 1;
            }
            if (size >= bestSize) {
                best = p[0];
                bestSize = size;
            }
        }
        return best;
    }

    private static String resolve(URL base, String v) {
        if (isMagnet(v)) return v;
        // A scheme other than the web's ("mailto:", "javascript:", "blob:").
        if (v.matches("(?s)[a-zA-Z][a-zA-Z0-9+.-]*:.*") && !v.regionMatches(true, 0, "http", 0, 4)) return null;
        try {
            URL u = new URL(base, v);
            if (parse(u.toString()) == null) return null;
            String s = u.toString();
            int hash = s.indexOf('#');
            if (hash >= 0) s = s.substring(0, hash);
            // "/../x" above the root, and characters an address can't hold as they are.
            s = s.replaceFirst("^(https?://[^/]+)(?:/\\.\\.)+/", "$1/");
            return unwrapRedirect(encodeOdd(s));
        } catch (Exception e) {
            return null;
        }
    }

    private static String encodeOdd(String s) {
        StringBuilder out = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); ) {
            int c = s.codePointAt(i);
            i += Character.charCount(c);
            if (c > 32 && c < 127) {
                out.append((char) c);
            } else {
                for (byte b : new String(Character.toChars(c)).getBytes(StandardCharsets.UTF_8)) {
                    out.append(String.format(Locale.US, "%%%02X", b & 0xff));
                }
            }
        }
        return out.toString();
    }

    private static String withoutComments(String html) {
        StringBuilder out = new StringBuilder(html.length());
        int from = 0;
        while (true) {
            int start = html.indexOf("<!--", from);
            int end = start < 0 ? -1 : html.indexOf("-->", start + 4);
            if (end < 0) return out.append(html, from, html.length()).toString();
            out.append(html, from, start);
            from = end + 3;
        }
    }

    private static final Set<String> LINK_ATTRS = set("href src data poster content value action");
    private static final Set<String> PLAYER_TAGS = set("video audio source embed object");

    /**
     * Everything downloadable on a page: links, players, pictures, embedded videos, magnets, and
     * addresses inside scripts.
     */
    public static PageLinks scanPage(String html, String pageUrl) {
        PageLinks out = new PageLinks();
        URL page = parse(pageUrl);
        if (page == null || html == null) return out;
        html = withoutComments(html);
        Matcher title = TITLE.matcher(html);
        if (title.find()) out.title = unescape(title.group(1).trim()).replaceAll("\\s+", " ");
        URL base = page;
        List<String> maybe = new ArrayList<>();

        Matcher tag = TAG.matcher(html);
        while (tag.find()) {
            String name = tag.group(1).toLowerCase(Locale.US);
            List<String[]> attrs = new ArrayList<>();
            Matcher a = ATTR.matcher(tag.group(2));
            while (a.find()) {
                String v = a.group(2) != null ? a.group(2) : a.group(3) != null ? a.group(3) : a.group(4);
                attrs.add(new String[]{a.group(1).toLowerCase(Locale.US), v == null ? "" : unescape(v.trim())});
            }
            if (name.equals("base")) {
                try {
                    if (get(attrs, "href") != null) base = new URL(page, get(attrs, "href"));
                } catch (Exception ignored) {
                    // an unusable <base>: keep the page's own address
                }
                continue;
            }
            if (name.equals("iframe") || name.equals("frame")) {
                String src = get(attrs, "src");
                if (src == null || src.isEmpty() || src.startsWith("about:")) src = get(attrs, "data-src");
                String u = src == null || src.isEmpty() ? null : resolve(base, src);
                if (u == null) continue;
                if (isSingleVideo(u)) push(out.videos, u);
                else if (namesAFile(u)) push(out.files, u);
                else if (!u.equals(page.toString())) push(out.frames, u);
                continue;
            }
            for (String[] attr : attrs) {
                String key = attr[0];
                String value = attr[1];
                if (value.isEmpty()) continue;
                if (key.equals("srcset") || key.equals("data-srcset")) {
                    String largest = largestOfSrcset(value);
                    String u = largest == null ? null : resolve(base, largest);
                    if (u != null && namesAFile(u)) push(out.files, u);
                    continue;
                }
                if (!LINK_ATTRS.contains(key) && !key.startsWith("data-")) continue;
                String u = resolve(base, value);
                // Free-form attributes: only complete addresses, or something that names a file.
                boolean free = !(key.equals("href") || key.equals("src") || key.equals("poster") || key.equals("data"));
                if (free && (value.matches("(?s).*\\s.*") || value.startsWith("{") || value.startsWith("[")
                        || !(value.contains("/") || (u != null && namesAFile(u))))) {
                    continue; // JSON in attributes is covered by the search over the whole page
                }
                if (u == null) continue;
                if (isMagnet(u)) {
                    push(out.files, u);
                } else if (isSingleVideo(u)) {
                    push(out.videos, u);
                } else if (namesAFile(u)) {
                    boolean loadedOnly = !name.equals("a") && FURNITURE.contains(extension(fileName(u)))
                            && !(name.equals("track") && key.equals("src"));
                    if (!loadedOnly) push(out.files, u);
                } else if (name.equals("a") && key.equals("href")
                        && (get(attrs, "download") != null || DOWNLOAD_WORD.matcher(u.substring(u.indexOf("://") + 3)).find())) {
                    push(maybe, u);
                } else if (PLAYER_TAGS.contains(name) && (key.equals("src") || key.equals("data"))) {
                    push(maybe, u);
                }
            }
        }
        // Players and download buttons often keep their address in a script.
        for (String l : findLinks(html)) {
            if (isMagnet(l) || (namesAFile(l) && !FURNITURE.contains(extension(fileName(l))))) push(out.files, l);
        }
        for (String m : maybe) if (!out.files.contains(m)) out.maybe.add(m);
        return out;
    }

    private static String get(List<String[]> attrs, String key) {
        for (String[] a : attrs) if (a[0].equals(key)) return a[1];
        return null;
    }

    /**
     * The file name in a Content-Disposition header, or null. {@code ;} inside quotes belongs to
     * the name, and {@code filename*} wins over {@code filename}.
     */
    public static String nameFromDisposition(String header) {
        if (header == null) return null;
        String plain = null;
        String extended = null;
        Matcher m = Pattern.compile("(?:^|;)\\s*(filename\\*?)\\s*=\\s*(\"((?:[^\"\\\\]|\\\\.)*)\"|[^;]*)", Pattern.CASE_INSENSITIVE).matcher(header);
        while (m.find()) {
            String v = m.group(3) != null ? m.group(3).replaceAll("\\\\([\"\\\\])", "$1") : m.group(2).trim();
            if (m.group(1).endsWith("*")) {
                String[] p = v.split("'", 3);
                extended = decode((p.length == 3 ? p[2] : v).replace("+", "%2B"));
            } else {
                plain = decode(v.replace("+", "%2B"));
            }
        }
        String name = extended != null && !extended.trim().isEmpty() ? extended : plain;
        return name == null || name.trim().isEmpty() ? null : name.trim();
    }

    /** A name that is safe to save under: no folders, no characters phones refuse. */
    public static String safeName(String name) {
        String s = name.replaceAll("[\\\\/:*?\"<>|\\x00-\\x1f]", "_").trim();
        while (s.startsWith(".")) s = s.substring(1);
        if (s.length() > 150) {
            String ext = extension(s);
            s = s.substring(0, 140) + (ext.isEmpty() || ext.length() > 8 ? "" : "." + ext);
        }
        return s.isEmpty() ? "download" : s;
    }
}
