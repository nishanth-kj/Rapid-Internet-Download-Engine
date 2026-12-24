package com.nishanth_kj.ride;

import android.util.Log;
import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.WindowManager;
import androidx.annotation.NonNull;
import androidx.appcompat.app.AppCompatDelegate;
import androidx.biometric.BiometricManager;
import androidx.biometric.BiometricPrompt;
import androidx.core.content.ContextCompat;
import androidx.fragment.app.FragmentActivity;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import org.json.JSONObject;
import android.webkit.CookieManager;
import org.json.JSONArray;
import java.util.Iterator;

/**
 * Process-wide setup: theme, download speed limit and the app lock.
 * The lock asks for a fingerprint, face or the device PIN when the app starts and
 * whenever it comes back from the background.
 */
public class App extends Application {
    /** Fingerprint/face, or the device PIN/pattern/password. */
    static final int LOCK_AUTHENTICATORS =
            BiometricManager.Authenticators.BIOMETRIC_WEAK | BiometricManager.Authenticators.DEVICE_CREDENTIAL;

    private static App INSTANCE;
    private int startedActivities;
    private boolean locked = true;
    private boolean prompting;
    private final Handler lockHandler = new Handler(Looper.getMainLooper());
    private final Runnable lockWhenBackgrounded = () -> {
        if (startedActivities == 0) locked = true;
    };

    @Override
    public void onCreate() {
        super.onCreate();
        INSTANCE = this;
        DownloadStore store = new DownloadStore(this);
        DirectFetch.cookies = url -> CookieManager.getInstance().getCookie(url);
        // Saved as it happens, not only while the list is on screen.
        DirectFetch.onChange = s -> store.upsert(s.url, s.path, s.name, 1, false, s.status);
        HlsEngine.onChange = s -> store.upsert(s.url, s.path, s.name, 1, false, s.status);
        AppSettings settings = new AppSettings(this);
        applyTheme(settings);
        applySpeedLimit(settings);
        registerActivityLifecycleCallbacks(new LockCallbacks());
    }

    /** Call before starting another activity in this app so the lock does not blank Settings. */
    static void noteInternalNavigation() {
        if (INSTANCE == null) return;
        INSTANCE.locked = false;
        INSTANCE.lockHandler.removeCallbacks(INSTANCE.lockWhenBackgrounded);
    }

    static void applyTheme(AppSettings settings) {
        int mode;
        switch (settings.theme()) {
            case AppSettings.THEME_LIGHT: mode = AppCompatDelegate.MODE_NIGHT_NO; break;
            case AppSettings.THEME_DARK: mode = AppCompatDelegate.MODE_NIGHT_YES; break;
            default: mode = AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM; break;
        }
        AppCompatDelegate.setDefaultNightMode(mode);
    }

    static void applySpeedLimit(AppSettings settings) {
        NativeEngine.setSpeedLimit(settings.speedLimitKbps() * 1024L);
        try {
            NativeEngine.setNetworkOptions(settings.proxy(), settings.userAgent(), settings.connectTimeout(),
                    settings.extraHeaders().replace("|", "\n"));
            JSONObject limits = settings.urlLimits();
            for (Iterator<String> it = limits.keys(); it.hasNext(); ) {
                String url = it.next();
                JSONArray v = limits.optJSONArray(url);
                if (v != null) NativeEngine.setUrlSpeedLimit(url, v.optLong(0) * 1024L / Math.max(1, v.optInt(1, 1)));
            }
        } catch (UnsatisfiedLinkError e) {
            // An older native library without these functions: keep the defaults instead of crashing.
            Log.w("RIDE", "native network options unavailable", e);
        }
    }

    /** True when this device can show the lock prompt (a screen lock or biometric is set up). */
    static boolean canLock(Context context) {
        return BiometricManager.from(context).canAuthenticate(LOCK_AUTHENTICATORS) == BiometricManager.BIOMETRIC_SUCCESS;
    }

    private final class LockCallbacks implements ActivityLifecycleCallbacks {
        @Override
        public void onActivityCreated(@NonNull Activity activity, Bundle state) {
            // Keep the list out of the recent-apps preview while the lock is on.
            if (new AppSettings(activity).appLock()) {
                activity.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            }
        }

        @Override
        public void onActivityStarted(@NonNull Activity activity) {
            startedActivities++;
            // Opening Settings pauses MainActivity first; delay the lock so in-app
            // navigation is not treated as "went to the background".
            lockHandler.removeCallbacks(lockWhenBackgrounded);
        }

        @Override
        public void onActivityResumed(@NonNull Activity activity) {
            if (activity instanceof SettingsActivity) {
                locked = false;
                Cover.show(activity);
                return;
            }
            if (!locked || prompting || !(activity instanceof FragmentActivity)) return;
            if (!new AppSettings(activity).appLock() || !canLock(activity)) {
                locked = false;
                return;
            }
            Cover.hide(activity, () -> promptUnlock((FragmentActivity) activity));
            promptUnlock((FragmentActivity) activity);
        }

        /** Shows the system unlock prompt; the lock screen stays (with its Unlock button) until it succeeds. */
        private void promptUnlock(FragmentActivity activity) {
            if (prompting || !locked) return;
            prompting = true;
            BiometricPrompt prompt = new BiometricPrompt(activity,
                    ContextCompat.getMainExecutor(activity), new BiometricPrompt.AuthenticationCallback() {
                @Override
                public void onAuthenticationSucceeded(@NonNull BiometricPrompt.AuthenticationResult result) {
                    prompting = false;
                    locked = false;
                    Cover.show(activity);
                }

                @Override
                public void onAuthenticationError(int code, @NonNull CharSequence message) {
                    // Cancelled or failed: stay on the lock screen; its Unlock button asks again.
                    prompting = false;
                }
            });
            try {
                prompt.authenticate(new BiometricPrompt.PromptInfo.Builder()
                        .setTitle("Unlock RIDE")
                        .setAllowedAuthenticators(LOCK_AUTHENTICATORS)
                        .build());
            } catch (RuntimeException e) {
                // The prompt couldn't open (e.g. the screen wasn't ready); the button retries.
                prompting = false;
            }
        }

        @Override
        public void onActivityStopped(@NonNull Activity activity) {
            startedActivities = Math.max(0, startedActivities - 1);
            // Every screen of the app is in the background: lock again (after a beat
            // so Settings / dialogs can start without re-locking).
            if (startedActivities == 0 && !activity.isChangingConfigurations()) {
                lockHandler.postDelayed(lockWhenBackgrounded, 800);
            }
        }

        @Override public void onActivityPaused(@NonNull Activity activity) {}
        @Override public void onActivitySaveInstanceState(@NonNull Activity activity, @NonNull Bundle out) {}
        @Override public void onActivityDestroyed(@NonNull Activity activity) {}
    }

    /** Hides the content behind the lock prompt. */
    /** The lock screen laid over the app while it is locked: logo, a line of text and Unlock. */
    private static final class Cover {
        private static final String TAG = "idr-lock-cover";

        static void hide(Activity a, Runnable onUnlock) {
            ViewGroup root = (ViewGroup) a.getWindow().getDecorView();
            if (root.findViewWithTag(TAG) != null) return;
            float dp = a.getResources().getDisplayMetrics().density;
            LinearLayout box = new LinearLayout(a);
            box.setTag(TAG);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setGravity(Gravity.CENTER);
            box.setClickable(true); // nothing behind it can be touched
            box.setBackgroundColor(0xFF121212);
            ImageView logo = new ImageView(a);
            logo.setImageResource(R.mipmap.ic_launcher);
            box.addView(logo, new LinearLayout.LayoutParams((int) (96 * dp), (int) (96 * dp)));
            TextView text = new TextView(a);
            text.setText("RIDE is locked");
            text.setTextColor(0xFFE0E0E0);
            text.setTextSize(16);
            text.setPadding(0, (int) (20 * dp), 0, (int) (20 * dp));
            box.addView(text);
            Button unlock = new Button(a);
            unlock.setText("Unlock");
            unlock.setOnClickListener(v -> onUnlock.run());
            box.addView(unlock);
            root.addView(box, new ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        }

        static void show(Activity a) {
            ViewGroup root = (ViewGroup) a.getWindow().getDecorView();
            View cover = root.findViewWithTag(TAG);
            if (cover != null) root.removeView(cover);
        }
    }
}
