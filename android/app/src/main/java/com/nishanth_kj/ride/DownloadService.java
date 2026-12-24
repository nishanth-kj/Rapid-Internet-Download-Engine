package com.nishanth_kj.ride;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import androidx.core.app.NotificationCompat;
import java.io.File;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import android.os.BatteryManager;
import android.net.wifi.WifiManager;
import android.os.VibrationEffect;
import android.os.Vibrator;

/**
 * Keeps HTTP workers and the torrent session alive while transfers run, and shows a
 * live progress notification: a summary plus one row per file (percent, size, speed).
 */
public class DownloadService extends Service {
    private static final String CHANNEL_ID = "idr_downloads";
    private static final String CHANNEL_DONE = "idr_finished";
    private static final String GROUP_PROGRESS = "idr.progress";
    private static final int ONGOING_ID = 1;
    private static final int BATTERY_ID = 2;
    private static final int ITEM_HTTP = 10_000;
    private static final int ITEM_HLS = 20_000;
    private static final int ITEM_TORRENT = 30_000;
    private static final int ITEM_DIRECT = 40_000;
    private static final int MAX_ITEM_NOTIFICATIONS = 8;

    static final String ACTION_PAUSE_ALL = "com.nishanth_kj.ride.PAUSE_ALL";
    static final String ACTION_RESUME_ALL = "com.nishanth_kj.ride.RESUME_ALL";
    static final String ACTION_PAUSE_ONE = "com.nishanth_kj.ride.PAUSE_ONE";
    static final String ACTION_RESUME_ONE = "com.nishanth_kj.ride.RESUME_ONE";
    static final String EXTRA_KIND = "kind";
    static final String EXTRA_ID = "id";

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Set<String> announced = new HashSet<>();
    private final Set<Integer> itemNotifs = new HashSet<>();
    private boolean firstPass = true;
    private AppSettings settings;
    private FloatingBubble bubble;
    /** Downloads this service paused to respect "downloads at once"; it resumes them. */
    private final LinkedHashSet<Slot> waiting = new LinkedHashSet<>();
    /** Jobs this service paused on ACTION_BATTERY_LOW; resumed on OKAY / charging. */
    private final LinkedHashSet<Slot> batteryPaused = new LinkedHashSet<>();
    /** Retries per failed download, and when the last one was. */
    private final Map<Integer, long[]> retries = new HashMap<>();
    private PowerManager.WakeLock wakeLock;

    private final Runnable tick = new Runnable() {
        @Override
        public void run() {
            update();
            handler.postDelayed(this, 1000);
        }
    };

    public static void ensureRunning(Context context) {
        Intent intent = new Intent(context, DownloadService.class);
        if (Build.VERSION.SDK_INT >= 26) {
            context.startForegroundService(intent);
        } else {
            context.startService(intent);
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        settings = new AppSettings(this);
        bubble = new FloatingBubble(this);
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (Build.VERSION.SDK_INT >= 26 && manager != null) {
            NotificationChannel progress = new NotificationChannel(CHANNEL_ID, "Downloads",
                    NotificationManager.IMPORTANCE_LOW);
            progress.setDescription("Live progress for each file");
            progress.setShowBadge(false);
            manager.createNotificationChannel(progress);
            NotificationChannel done = new NotificationChannel(CHANNEL_DONE, "Finished downloads",
                    NotificationManager.IMPORTANCE_DEFAULT);
            done.setDescription("One notice when a file finishes");
            manager.createNotificationChannel(done);
        }
        startForeground(ONGOING_ID, buildSummary("Downloads running", "Waiting for transfers…",
                0, 0, Collections.emptyList()));
        TorrentEngine.get().configure(settings);
        TorrentEngine.get().start();
        IntentFilter battery = new IntentFilter();
        battery.addAction(Intent.ACTION_BATTERY_LOW);
        battery.addAction(Intent.ACTION_BATTERY_OKAY);
        battery.addAction(Intent.ACTION_POWER_CONNECTED);
        registerReceiver(lowBattery, battery);
        handler.post(tick);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null) {
            String action = intent.getAction();
            if (ACTION_PAUSE_ALL.equals(action)) {
                pauseEveryEngine();
            } else if (ACTION_RESUME_ALL.equals(action)) {
                resumeEveryEngine();
            } else if (ACTION_PAUSE_ONE.equals(action) || ACTION_RESUME_ONE.equals(action)) {
                one(intent.getStringExtra(EXTRA_KIND), intent.getIntExtra(EXTRA_ID, -1),
                        ACTION_PAUSE_ONE.equals(action));
            }
        }
        return START_STICKY;
    }

    private void one(String kind, int id, boolean pause) {
        if (id < 0 || kind == null) return;
        switch (kind) {
            case "http":
                if (pause) NativeEngine.pause(id); else NativeEngine.resume(id);
                break;
            case "hls":
                if (pause) HlsEngine.get().pause(id); else HlsEngine.get().resume(id);
                break;
            case "direct":
                if (pause) DirectFetch.get().pause(id); else DirectFetch.get().resume(id);
                break;
            case "torrent":
                if (pause) TorrentEngine.get().pause(id); else TorrentEngine.get().resume(id);
                break;
            default:
                break;
        }
    }

    private void pauseEveryEngine() {
        NativeEngine.pauseAll();
        TorrentEngine.get().pauseAll();
        HlsEngine.get().pauseAll();
        DirectFetch.get().pauseAll();
    }

    private void resumeEveryEngine() {
        NativeEngine.resumeAll();
        TorrentEngine.get().resumeAll();
        HlsEngine.get().resumeAll();
        DirectFetch.get().resumeAll();
    }

    /** Settings › Battery: pause everything when Android reports low battery. */
    private final BroadcastReceiver lowBattery = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (!settings.pauseOnLowBattery() || intent == null) return;
            String action = intent.getAction();
            if (Intent.ACTION_BATTERY_LOW.equals(action)) {
                pauseForBattery(context);
            } else if (Intent.ACTION_BATTERY_OKAY.equals(action)
                    || Intent.ACTION_POWER_CONNECTED.equals(action)) {
                resumeAfterBattery();
            }
        }
    };

    private void pauseForBattery(Context context) {
        batteryPaused.clear();
        collectRunning(batteryPaused);
        pauseEveryEngine();
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) {
            manager.notify(BATTERY_ID, new NotificationCompat.Builder(context, CHANNEL_DONE)
                    .setContentTitle("Downloads paused")
                    .setContentText("The battery is low. They resume when you charge, or from this notice.")
                    .setSmallIcon(R.mipmap.ic_launcher)
                    .addAction(0, "Resume all", action(ACTION_RESUME_ALL))
                    .setAutoCancel(true)
                    .build());
        }
    }

    private void resumeAfterBattery() {
        if (batteryPaused.isEmpty()) return;
        for (Slot s : new ArrayList<>(batteryPaused)) resumeSlot(s);
        batteryPaused.clear();
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) manager.cancel(BATTERY_ID);
    }

    @Override
    public void onDestroy() {
        try {
            unregisterReceiver(lowBattery);
        } catch (IllegalArgumentException ignored) {
            // wasn't registered
        }
        handler.removeCallbacks(tick);
        cancelItemNotifications();
        if (bubble != null) bubble.hide();
        keepAwake(false);
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    /** Sums active downloads and speed, and posts per-file progress + finished notices. */
    private void update() {
        List<Row> rows = new ArrayList<>();
        int active = 0;
        long done = 0, total = 0;
        double speed = 0;
        try {
            JSONArray arr = new JSONArray(NativeEngine.getAllDownloads());
            manageQueue(arr);
            for (int i = 0; i < arr.length(); i++) {
                JSONObject o = arr.getJSONObject(i);
                int status = o.getInt("status");
                int id = o.getInt("id");
                String name = o.optString("filename", "Download");
                long d = o.optLong("downloaded", 0);
                long t = o.optLong("total", 0);
                double sp = o.optDouble("speed", 0);
                String key = "h" + id;
                if (status == 1) {
                    active++;
                    speed += sp;
                    done += d;
                    total += t;
                }
                if (status != 3) {
                    rows.add(new Row(ITEM_HTTP + id, "http", id, name, status, d, t, sp));
                }
                finished(key, status == 3, name, o.optString("destination", null), t > 0 ? t : d);
            }
        } catch (Exception ignored) {
            // no downloads yet, or the engine returned nothing
        }
        for (HlsEngine.Snapshot s : HlsEngine.get().snapshots()) {
            if (s.status == 1) {
                active++;
                speed += s.speed;
                done += s.downloaded;
                total += s.total;
            }
            if (s.status != 3) {
                rows.add(new Row(ITEM_HLS + s.id, "hls", s.id, s.name, s.status, s.downloaded, s.total, s.speed));
            }
            finished("s" + s.id, s.status == 3, s.name, s.path, s.total > 0 ? s.total : s.downloaded);
        }
        for (DirectFetch.Snapshot s : DirectFetch.get().snapshots()) {
            if (s.status == 1) {
                active++;
                speed += s.speed;
                done += s.downloaded;
                total += s.total;
            }
            if (s.status != 3) {
                rows.add(new Row(ITEM_DIRECT + s.id, "direct", s.id, s.name, s.status,
                        s.downloaded, s.total, s.speed));
            }
            finished("d" + s.id, s.status == 3, s.name, s.path, s.total > 0 ? s.total : s.downloaded);
        }
        for (TorrentEngine.Snapshot s : TorrentEngine.get().snapshots()) {
            if (s.status == 1) {
                active++;
                speed += s.speed;
                done += s.downloaded;
                total += s.total;
            }
            if (s.status != 3) {
                rows.add(new Row(ITEM_TORRENT + s.id, "torrent", s.id, s.name, s.status, s.downloaded, s.total, s.speed));
            }
            finished("t" + s.id, s.status == 3, s.name, null, s.total > 0 ? s.total : s.downloaded);
        }
        firstPass = false;
        bubble.update(settings.floatingWindow(), active, rate(speed));
        keepAwake(active > 0 && settings.keepAwake());

        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager == null) return;
        if (!settings.progressNotification()) {
            cancelItemNotifications();
            manager.notify(ONGOING_ID, buildSummary("Downloads running",
                    active == 0 ? "Progress hidden in Settings" : active + " active",
                    0, 0, Collections.emptyList()));
            return;
        }
        String title = active == 0
                ? (rows.isEmpty() ? "No active downloads" : rows.size() + " in the list")
                : active + (active == 1 ? " download" : " downloads") + " · " + rate(speed);
        String text = total > 0 ? bytes(done) + " of " + bytes(total) : (active > 0 ? rate(speed) : "Tap to open RIDE");
        int pct = total > 0 ? (int) Math.min(100, done * 100 / total) : 0;
        manager.notify(ONGOING_ID, buildSummary(title, text, pct, active, rows));
        postItemNotifications(manager, rows);
    }

    private void postItemNotifications(NotificationManager manager, List<Row> rows) {
        Set<Integer> live = new HashSet<>();
        int posted = 0;
        for (Row row : rows) {
            if (row.status == 3) continue;
            if (posted >= MAX_ITEM_NOTIFICATIONS) break;
            live.add(row.notifId);
            manager.notify(row.notifId, buildItem(row));
            posted++;
        }
        for (Integer id : new ArrayList<>(itemNotifs)) {
            if (!live.contains(id)) manager.cancel(id);
        }
        itemNotifs.clear();
        itemNotifs.addAll(live);
    }

    private void cancelItemNotifications() {
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) {
            for (Integer id : itemNotifs) manager.cancel(id);
        }
        itemNotifs.clear();
    }

    /**
     * Settings › Downloads: at most N downloads run at once (extra ones are paused here and
     * resumed in order), and failed downloads are retried up to 3 times, 15 s apart.
     * Native HTTP, HLS, direct-fetch and torrent jobs all count toward the cap.
     */
    private void manageQueue(JSONArray arr) throws JSONException {
        long now = System.currentTimeMillis();
        for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.getJSONObject(i);
            int id = o.getInt("id"), status = o.getInt("status");
            if (status == 4 && settings.autoRetry()) {
                long[] r = retries.get(id);
                if (r == null) retries.put(id, r = new long[] {0, now});
                if (r[0] < 3 && now - r[1] >= 15_000) {
                    r[0]++;
                    r[1] = now;
                    NativeEngine.resume(id);
                } else if (r[0] >= 3) {
                    failed(id, o.optString("filename"));
                }
            } else if (status == 4 && !o.optBoolean("resumable", true) && settings.autoRestartNonResumable()
                    && restartedOnce.add(id)) {
                // The server can't continue this one: start it over (once).
                try {
                    NativeEngine.restart(id);
                } catch (UnsatisfiedLinkError e) {
                    failed(id, o.optString("filename"));
                }
            } else if (status == 4) {
                failed(id, o.optString("filename"));
            } else if (status == 3) {
                retries.remove(id);
                failedAnnounced.remove(id);
            }
        }

        List<Slot> running = new ArrayList<>();
        Set<Slot> paused = new HashSet<>();
        collectByStatus(arr, running, paused);
        waiting.retainAll(paused); // removed, finished or resumed by hand
        int max = settings.maxActive();
        if (max > 0 && running.size() > max) {
            for (Slot s : running.subList(max, running.size())) {
                pauseSlot(s);
                waiting.add(s);
            }
        } else if ((max == 0 || running.size() < max) && !batteryTooLow()) {
            int free = max == 0 ? waiting.size() : max - running.size();
            java.util.Iterator<Slot> it = waiting.iterator();
            while (free-- > 0 && it.hasNext()) {
                Slot s = it.next();
                it.remove();
                resumeSlot(s);
            }
        }
    }

    private void collectRunning(Set<Slot> dest) {
        JSONArray arr;
        try {
            arr = new JSONArray(NativeEngine.getAllDownloads());
        } catch (Exception e) {
            arr = new JSONArray();
        }
        try {
            collectByStatus(arr, dest, null);
        } catch (JSONException ignored) {
            // malformed engine payload
        }
    }

    private void collectByStatus(JSONArray arr, Collection<Slot> running, Set<Slot> paused)
            throws JSONException {
        for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.getJSONObject(i);
            Slot s = new Slot("http", o.getInt("id"));
            int status = o.getInt("status");
            if (status == 1) running.add(s);
            else if (status == 2 && paused != null) paused.add(s);
        }
        for (HlsEngine.Snapshot snap : HlsEngine.get().snapshots()) {
            Slot s = new Slot("hls", snap.id);
            if (snap.status == 1) running.add(s);
            else if (snap.status == 2 && paused != null) paused.add(s);
        }
        for (DirectFetch.Snapshot snap : DirectFetch.get().snapshots()) {
            Slot s = new Slot("direct", snap.id);
            if (snap.status == 1) running.add(s);
            else if (snap.status == 2 && paused != null) paused.add(s);
        }
        for (TorrentEngine.Snapshot snap : TorrentEngine.get().snapshots()) {
            Slot s = new Slot("torrent", snap.id);
            if (snap.status == 1) running.add(s);
            else if (snap.status == 2 && paused != null) paused.add(s);
        }
    }

    private void pauseSlot(Slot s) {
        one(s.kind, s.id, true);
    }

    private void resumeSlot(Slot s) {
        one(s.kind, s.id, false);
    }

    /** Settings › Don't start below battery: true while not charging and under the limit. */
    private boolean batteryTooLow() {
        int min = settings.minBattery();
        if (min <= 0) return false;
        BatteryManager bm = (BatteryManager) getSystemService(Context.BATTERY_SERVICE);
        if (bm == null || bm.isCharging()) return false;
        int pct = bm.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY);
        return pct > 0 && pct < min;
    }

    private WifiManager.WifiLock wifiLock;

    private void keepAwake(boolean on) {
        // Settings › Keep Wi-Fi on while downloading.
        if (on && wifiLock == null && settings.wifiLock()) {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm != null) {
                wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "idr:downloads");
                wifiLock.acquire();
            }
        } else if (!on && wifiLock != null) {
            if (wifiLock.isHeld()) wifiLock.release();
            wifiLock = null;
        }
        if (on && wakeLock == null) {
            PowerManager pm = getSystemService(PowerManager.class);
            if (pm == null) return;
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "idr:downloads");
            wakeLock.acquire(6 * 60 * 60 * 1000L);
        } else if (!on && wakeLock != null) {
            if (wakeLock.isHeld()) wakeLock.release();
            wakeLock = null;
        }
    }

    /** One "finished" notification per download that finished while the app ran. */
    private final Set<Integer> failedAnnounced = new HashSet<>();
    /** Downloads already restarted from 0 because their server can't resume. */
    private final Set<Integer> restartedOnce = new HashSet<>();

    /** Settings › Notify when a download fails: once per failure, after the retries. */
    private void failed(int id, String name) {
        if (firstPass || !failedAnnounced.add(id) || !settings.notifyFailed()) return;
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager == null) return;
        manager.notify(0x20000000 | id, new NotificationCompat.Builder(this, CHANNEL_DONE)
                .setContentTitle(name == null || name.isEmpty() ? "Download failed" : name)
                .setContentText("Download failed. Open the app to retry.")
                .setSmallIcon(R.mipmap.ic_launcher)
                .setContentIntent(openApp())
                .setAutoCancel(true)
                .build());
    }

    private void finished(String key, boolean isDone, String name, String path, long size) {
        if (!isDone) {
            announced.remove(key);
            return;
        }
        if (announced.contains(key)) return;
        announced.add(key);
        if (firstPass) return; // already finished before
        if (path != null && settings.moveFinished()) {
            new Thread(() -> FileTools.moveToDownloads(this, new File(path)), "move-finished").start();
        }
        if (settings.vibrateFinished()) {
            Vibrator vibrator = getSystemService(Vibrator.class);
            if (vibrator != null && vibrator.hasVibrator()) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    vibrator.vibrate(VibrationEffect.createOneShot(250, VibrationEffect.DEFAULT_AMPLITUDE));
                } else {
                    vibrator.vibrate(250);
                }
            }
        }
        if (!settings.notifyFinished()) return;
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager == null) return;
        String sizeText = size > 0 ? bytes(size) : "";
        Notification n = new NotificationCompat.Builder(this, CHANNEL_DONE)
                .setContentTitle(name == null || name.isEmpty() ? "Download finished" : name)
                .setContentText(sizeText.isEmpty() ? "Download finished" : "Finished · " + sizeText)
                .setStyle(new NotificationCompat.BigTextStyle()
                        .bigText((name == null ? "File" : name)
                                + " finished"
                                + (sizeText.isEmpty() ? "" : " (" + sizeText + ")")))
                .setSmallIcon(R.mipmap.ic_launcher)
                .setContentIntent(openApp())
                .setAutoCancel(true)
                .build();
        manager.notify(Math.abs(key.hashCode()) | 0x40000000, n);
    }

    private Notification buildSummary(String title, String text, int pct, int active, List<Row> rows) {
        NotificationCompat.Builder b = new NotificationCompat.Builder(this, CHANNEL_ID)
                .setContentTitle(title)
                .setContentText(text)
                .setSmallIcon(R.mipmap.ic_launcher)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(openApp())
                .setGroup(GROUP_PROGRESS)
                .setGroupSummary(true)
                .setStyle(summaryStyle(title, text, rows))
                .addAction(0, "Pause all", action(ACTION_PAUSE_ALL))
                .addAction(0, "Resume all", action(ACTION_RESUME_ALL))
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE);
        if (active > 0) b.setProgress(100, pct, pct <= 0);
        else b.setProgress(0, 0, false);
        if (!rows.isEmpty()) b.setSubText(rows.size() + (rows.size() == 1 ? " file" : " files"));
        return b.build();
    }

    private NotificationCompat.Style summaryStyle(String title, String text, List<Row> rows) {
        if (rows.isEmpty()) {
            return new NotificationCompat.BigTextStyle().setBigContentTitle(title).bigText(text);
        }
        StringBuilder body = new StringBuilder();
        for (int i = 0; i < rows.size(); i++) {
            if (i > 0) body.append('\n');
            Row r = rows.get(i);
            body.append(r.shortName())
                    .append("  ")
                    .append(r.statusLabel())
                    .append("  ")
                    .append(r.detail());
        }
        return new NotificationCompat.BigTextStyle()
                .setBigContentTitle(title)
                .bigText(body.toString());
    }

    private Notification buildItem(Row row) {
        boolean running = row.status == 1;
        boolean unknown = row.total <= 0;
        int pct = row.percent();
        NotificationCompat.Builder b = new NotificationCompat.Builder(this, CHANNEL_ID)
                .setContentTitle(row.name)
                .setContentText(row.statusLabel() + " · " + row.detail())
                .setSmallIcon(R.mipmap.ic_launcher)
                .setOngoing(running || row.status == 0 || row.status == 2)
                .setOnlyAlertOnce(true)
                .setContentIntent(openApp())
                .setGroup(GROUP_PROGRESS)
                .setSortKey(String.format(Locale.US, "%02d-%s", row.status, row.name))
                .setStyle(new NotificationCompat.BigTextStyle()
                        .setBigContentTitle(row.name)
                        .bigText(row.statusLabel() + "\n" + row.detail()));
        if (row.status == 4) {
            b.setProgress(0, 0, false);
        } else if (running && unknown) {
            b.setProgress(100, 0, true);
        } else {
            b.setProgress(100, pct, false);
        }
        if (row.status == 1) {
            b.addAction(0, "Pause", itemAction(ACTION_PAUSE_ONE, row));
        } else if (row.status == 0 || row.status == 2 || row.status == 4) {
            b.addAction(0, "Resume", itemAction(ACTION_RESUME_ONE, row));
        }
        return b.build();
    }

    private PendingIntent action(String name) {
        Intent i = new Intent(this, DownloadService.class).setAction(name);
        return PendingIntent.getService(this, name.hashCode(), i,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private PendingIntent itemAction(String action, Row row) {
        Intent i = new Intent(this, DownloadService.class)
                .setAction(action)
                .putExtra(EXTRA_KIND, row.kind)
                .putExtra(EXTRA_ID, row.engineId);
        int code = row.notifId * 2 + (ACTION_PAUSE_ONE.equals(action) ? 1 : 0);
        return PendingIntent.getService(this, code, i,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private PendingIntent openApp() {
        Intent i = new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return PendingIntent.getActivity(this, 0, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static String bytes(long b) {
        if (b < 1024) return b + " B";
        double v = b;
        String[] units = {"KB", "MB", "GB", "TB"};
        int u = -1;
        while (v >= 1024 && u < units.length - 1) {
            v /= 1024;
            u++;
        }
        return String.format(Locale.US, "%.1f %s", v, units[u]);
    }

    static String rate(double bytesPerSec) {
        return bytes((long) bytesPerSec) + "/s";
    }

    /** One job in any engine, used by the shared queue and battery pause. */
    private static final class Slot {
        final String kind;
        final int id;

        Slot(String kind, int id) {
            this.kind = kind;
            this.id = id;
        }

        @Override
        public boolean equals(Object o) {
            if (this == o) return true;
            if (!(o instanceof Slot)) return false;
            Slot other = (Slot) o;
            return id == other.id && kind.equals(other.kind);
        }

        @Override
        public int hashCode() {
            return 31 * kind.hashCode() + id;
        }
    }

    private static final class Row {
        final int notifId;
        final String kind;
        final int engineId;
        final String name;
        final int status;
        final long done;
        final long total;
        final double speed;

        Row(int notifId, String kind, int engineId, String name, int status, long done, long total, double speed) {
            this.notifId = notifId;
            this.kind = kind;
            this.engineId = engineId;
            this.name = name == null || name.isEmpty() ? "Download" : name;
            this.status = status;
            this.done = Math.max(0, done);
            this.total = Math.max(0, total);
            this.speed = speed;
        }

        int percent() {
            if (total <= 0) return 0;
            return (int) Math.min(100, done * 100 / total);
        }

        String shortName() {
            if (name.length() <= 28) return name;
            return name.substring(0, 12) + "…" + name.substring(name.length() - 12);
        }

        String statusLabel() {
            switch (status) {
                case 0: return "Queued";
                case 1: return "Downloading";
                case 2: return "Paused";
                case 3: return "Finished";
                case 4: return "Failed";
                default: return "Status " + status;
            }
        }

        String detail() {
            if (status == 4) return done > 0 ? bytes(done) + " saved" : "Will retry if enabled";
            String size = total > 0 ? bytes(done) + " of " + bytes(total) : bytes(done);
            String pct = total > 0 ? percent() + "%" : "…";
            if (status == 1) return pct + " · " + size + " · " + rate(speed);
            if (status == 2) return "Paused · " + pct + " · " + size;
            if (status == 0) return "Waiting · " + pct + " · " + size;
            return pct + " · " + size;
        }
    }
}
