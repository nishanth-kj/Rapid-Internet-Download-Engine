package com.nishanth_kj.ride;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

public class YoutubeHelperTest {
    @Test
    public void knowsVideoLinks() {
        for (String yes : new String[]{"https://www.youtube.com/watch?list=1&v=aqz-KE-bpKQ&t=3", "https://youtu.be/aqz-KE-bpKQ", "https://m.youtube.com/shorts/aqz-KE-bpKQ", "https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ"}) {
            assertTrue(yes, YoutubeHelper.isWatchUrl(yes));
            assertEquals("aqz-KE-bpKQ", YoutubeHelper.videoId(yes));
        }
        for (String no : new String[]{"https://www.youtube.com/@name", "https://www.youtube.com/watch", "https://notyoutube.com/watch?v=aqz-KE-bpKQ", "https://a.example/?u=https://youtu.be/aqz-KE-bpKQ", "nonsense", null}) {
            assertFalse(no, YoutubeHelper.isWatchUrl(no));
        }
    }

    @Test
    public void readsTheAnswer() throws Exception {
        YoutubeHelper.Video v = YoutubeHelper.parse("{\"playabilityStatus\":{\"status\":\"OK\"},\"videoDetails\":{\"title\":\" A {film} \"},\"streamingData\":{\"hlsManifestUrl\":\"https://m.example/x\"}}");
        assertEquals("A {film}", v.title);
        assertEquals("https://m.example/x", v.playlist);
    }

    private static void refuses(String json, String why) {
        try {
            YoutubeHelper.parse(json);
        } catch (Exception e) {
            assertTrue(e.getMessage(), e.getMessage().contains(why));
            return;
        }
        fail(why);
    }

    @Test
    public void saysWhyAVideoCantBeSaved() {
        refuses("{\"playabilityStatus\":{\"status\":\"LOGIN_REQUIRED\",\"reason\":\"Private video\"}}", "Private video");
        refuses("{}", "can't be played");
        refuses("{\"playabilityStatus\":{\"status\":\"OK\"},\"videoDetails\":{\"isLive\":true}}", "live");
        refuses("{\"playabilityStatus\":{\"status\":\"OK\"},\"streamingData\":{}}", "didn't offer");
    }
}
