package io.github.mobereal.watersim;

import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.graphics.Insets;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.view.DisplayCutout;
import android.view.Surface;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * The app itself is written in Rust. This tells it about the tilt of the phone and the edges of the screen, and
 * downloads and installs updates for it.
 */
public final class MainActivity extends NativeActivity implements SensorEventListener {
    static {
        System.loadLibrary("water");
    }

    private SensorManager sensors;
    private Sensor gravity;

    /** Which way is up, along the screen; 1 is upright. Returns whether the water follows it. */
    private static native boolean tilted(float right, float up);

    /** Pixels at each side that are cut out of the screen or belong to the system. */
    private static native void inset(int left, int top, int right, int bottom);

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        getWindow().getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            passOn(insets);
            return view.onApplyWindowInsets(insets);
        });
        sensors = getSystemService(SensorManager.class);
        gravity = sensors.getDefaultSensor(Sensor.TYPE_GRAVITY);
        if (gravity == null) {
            gravity = sensors.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (gravity != null) {
            sensors.registerListener(this, gravity, SensorManager.SENSOR_DELAY_GAME);
        }
    }

    @Override
    protected void onPause() {
        sensors.unregisterListener(this);
        super.onPause();
    }

    @Override
    public void finish() {
        Log.i("MoBeWaterSim", "Closing", new Throwable("asked for here")); // the app isn't meant to close itself
        super.finish();
    }

    @Override
    protected void onDestroy() {
        Log.i("MoBeWaterSim", "Ending; the screen is being replaced: " + isChangingConfigurations());
        // The Rust side can only start once per process, so the next start gets a fresh one.
        // Settings were already saved when the app left the screen.
        System.exit(0);
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            hideBars();
        }
    }

    @Override
    @SuppressWarnings("deprecation") // getDefaultDisplay works on every version
    public void onSensorChanged(SensorEvent event) {
        float x = event.values[0] / SensorManager.GRAVITY_EARTH;
        float y = event.values[1] / SensorManager.GRAVITY_EARTH;
        // The sensor's axes stay with the phone when the picture turns.
        boolean follows = switch (getWindowManager().getDefaultDisplay().getRotation()) {
            case Surface.ROTATION_90 -> tilted(-y, x);
            case Surface.ROTATION_180 -> tilted(-x, -y);
            case Surface.ROTATION_270 -> tilted(y, -x);
            default -> tilted(x, y);
        };
        // A screen that turns itself would get in the way of tilting the water.
        int turning = follows ? ActivityInfo.SCREEN_ORIENTATION_LOCKED : ActivityInfo.SCREEN_ORIENTATION_FULL_USER;
        if (getRequestedOrientation() != turning) {
            setRequestedOrientation(turning);
        }
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}

    /** Saves what is at a web address in a file. Returns what went wrong, or null. The Rust side calls this. */
    public String save(String address, String file) {
        HttpURLConnection connection = null;
        try {
            connection = (HttpURLConnection) new URL(address).openConnection();
            connection.setConnectTimeout(20_000);
            connection.setReadTimeout(30_000);
            connection.setRequestProperty("User-Agent", "mobe-water-sim");
            int answer = connection.getResponseCode();
            if (answer != HttpURLConnection.HTTP_OK) {
                return "GitHub answered with error " + answer + ".";
            }
            try (InputStream from = connection.getInputStream(); OutputStream to = new FileOutputStream(file)) {
                byte[] part = new byte[65536];
                for (int size; (size = from.read(part)) >= 0; ) {
                    to.write(part, 0, size);
                }
            }
            return null;
        } catch (IOException | RuntimeException e) {
            Log.w("MoBeWaterSim", "Download failed", e);
            return "The download failed. Check the internet connection.";
        } finally {
            if (connection != null) {
                connection.disconnect();
            }
        }
    }

    /**
     * Opens Android's installer with the downloaded update. It asks for permission, and only accepts an app that is
     * signed with the same key. Returns what went wrong, or null. The Rust side calls this.
     */
    public String installUpdate() {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW)
                    .setDataAndType(UpdateFile.ADDRESS, UpdateFile.TYPE)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
            return null;
        } catch (ActivityNotFoundException | SecurityException e) {
            Log.w("MoBeWaterSim", "No installer", e);
            return "This phone doesn't let apps install updates.";
        }
    }

    @SuppressWarnings("deprecation") // the older way, for Android 10 and before
    private void hideBars() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            WindowInsetsController bars = getWindow().getInsetsController();
            if (bars != null) {
                bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                bars.hide(WindowInsets.Type.systemBars());
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    private static void passOn(WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Insets i = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            inset(i.left, i.top, i.right, i.bottom);
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            DisplayCutout cut = insets.getDisplayCutout();
            if (cut == null) {
                inset(0, 0, 0, 0);
            } else {
                inset(cut.getSafeInsetLeft(), cut.getSafeInsetTop(), cut.getSafeInsetRight(), cut.getSafeInsetBottom());
            }
        }
    }
}
