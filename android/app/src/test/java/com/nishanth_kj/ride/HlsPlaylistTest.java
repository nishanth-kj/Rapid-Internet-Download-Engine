package com.nishanth_kj.ride;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import java.util.List;
import org.junit.Test;

public class HlsPlaylistTest {
    private static final String BASE = "https://v.example/a/master.m3u8?t=1";

    @Test
    public void picksTheBestPictureAndItsSound() throws Exception {
        String master = "#EXTM3U\n"
                + "#EXT-X-MEDIA:URI=\"low.m3u8\",TYPE=AUDIO,GROUP-ID=\"1\",NAME=\"Default, low\",DEFAULT=YES\n"
                + "#EXT-X-MEDIA:URI=\"fr.m3u8\",TYPE=AUDIO,GROUP-ID=\"2\",DEFAULT=NO\n"
                + "#EXT-X-MEDIA:URI=\"/en.m3u8\",TYPE=AUDIO,GROUP-ID=\"2\",DEFAULT=YES\n"
                + "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",URI=\"s.m3u8\"\n"
                + "#EXT-X-STREAM-INF:BANDWIDTH=300,CODECS=\"avc1.4D,mp4a.40.5\",RESOLUTION=426x240,AUDIO=\"1\"\r\nv240.m3u8\r\n"
                + "#EXT-X-STREAM-INF:BANDWIDTH=7000,CODECS=\"avc1.64,mp4a.40.2\",RESOLUTION=1920x1080,AUDIO=\"2\"\nv1080.m3u8\n"
                + "#EXT-X-STREAM-INF:BANDWIDTH=9000,CODECS=\"avc1.64,mp4a.40.2\",RESOLUTION=1280x720,AUDIO=\"2\"\nv720.m3u8\n"
                + "#EXT-X-STREAM-INF:BANDWIDTH=99999,CODECS=\"vp09.00\",RESOLUTION=3840x2160,AUDIO=\"2\"\nv2160.m3u8\n";
        HlsPlaylist.Choice c = HlsPlaylist.choose(BASE, master);
        assertEquals("https://v.example/a/v1080.m3u8", c.video);
        assertEquals("https://v.example/en.m3u8", c.audio);
    }

    @Test
    public void soundInsideTheVideoNeedsNoSecondDownload() throws Exception {
        String master = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",DEFAULT=YES\n#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nx.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2\ny.m3u8";
        HlsPlaylist.Choice c = HlsPlaylist.choose(BASE, master);
        assertEquals("https://v.example/a/y.m3u8", c.video);
        assertNull(c.audio);
        assertNull(HlsPlaylist.choose(BASE, "#EXTM3U\n#EXTINF:4,\n1.ts"));
    }

    @Test
    public void readsSegmentsKeysAndRanges() throws Exception {
        List<HlsPlaylist.Segment> s = HlsPlaylist.segments(BASE, "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"100@0\"\n"
                + "#EXT-X-BYTERANGE:50@100\nall.mp4\n#EXT-X-BYTERANGE:60\nall.mp4\n"
                + "#EXT-X-KEY:METHOD=AES-128,URI=\"k?a=1,2\",IV=0xAB\n3.ts\n#EXT-X-KEY:METHOD=NONE\n4.ts\n");
        assertEquals(5, s.size());
        assertEquals("https://v.example/a/init.mp4 0 100", s.get(0).url + " " + s.get(0).offset + " " + s.get(0).length);
        assertEquals("100 50", s.get(1).offset + " " + s.get(1).length);
        assertEquals("150 60", s.get(2).offset + " " + s.get(2).length);
        assertEquals("https://v.example/a/k?a=1,2 AB 9 -1", s.get(3).keyUrl + " " + s.get(3).iv + " " + s.get(3).sequence + " " + s.get(3).length);
        assertNull(s.get(4).keyUrl);
    }

    @Test
    public void refusesWhatItCantSave() throws Exception {
        for (String bad : new String[]{"<html>", "#EXTM3U\n", "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n1.ts"}) {
            try {
                HlsPlaylist.segments(BASE, bad);
                fail(bad);
            } catch (Exception e) {
                assertTrue(e.getMessage(), e.getMessage().matches("not a stream.*|the playlist has no.*|this stream is protected.*"));
            }
        }
    }

    @Test
    public void findsTheSoundAfterAnId3Tag() {
        byte[] d = new byte[40];
        d[0] = 'I';
        d[1] = 'D';
        d[2] = '3';
        d[9] = 20;
        assertEquals(30, HlsPlaylist.id3Length(d));
        d[8] = 1; // says it is longer than the data
        assertEquals(0, HlsPlaylist.id3Length(d));
        assertEquals(0, HlsPlaylist.id3Length(new byte[]{(byte) 0xff, (byte) 0xf1}));
    }
}
