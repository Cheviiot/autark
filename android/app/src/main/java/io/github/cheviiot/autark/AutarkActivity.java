package io.github.cheviiot.autark;

import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

import dev.gpui.mobile.GpuiInputActivity;

/**
 * Minimal Android integration adapter.
 *
 * All UI, rendering, terminal and package management run in Rust.  This class
 * only hides the system bars for the fullscreen terminal experience and exposes
 * a few Android services to the Rust side through JNI.
 */
public class AutarkActivity extends GpuiInputActivity {
    private static final int REQ_PICK_TREE = 4201;
    private static volatile String pendingTreeUri = null;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        applyImmersive();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            applyImmersive();
        }
    }

    private void applyImmersive() {
        getWindow().setDecorFitsSystemWindows(false);
        WindowInsetsController controller = getWindow().getInsetsController();
        if (controller != null) {
            controller.setSystemBarsBehavior(
                    WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            controller.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
        }
    }

    /** Files directory where the Autark prefix and home live. */
    public String autarkFilesDir() {
        return getFilesDir().getAbsolutePath();
    }

    public String autarkCacheDir() {
        return getCacheDir().getAbsolutePath();
    }

    public int autarkSdkInt() {
        return android.os.Build.VERSION.SDK_INT;
    }

    public String autarkDeviceModel() {
        return android.os.Build.MANUFACTURER + " " + android.os.Build.MODEL;
    }

    /** Open a URL with the system browser (used for package homepages). */
    public void autarkOpenUrl(String url) {
        try {
            Intent intent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(intent);
        } catch (Exception ignored) {
        }
    }

    /** Share text via the Android share sheet (diagnostics, copied output). */
    public void autarkShareText(String text) {
        try {
            Intent intent = new Intent(Intent.ACTION_SEND);
            intent.setType("text/plain");
            intent.putExtra(Intent.EXTRA_TEXT, text);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(Intent.createChooser(intent, "Share"));
        } catch (Exception ignored) {
        }
    }

    /** Launch the Storage Access Framework directory picker. */
    public void autarkPickTree() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        startActivityForResult(intent, REQ_PICK_TREE);
    }

    /** Returns the picked tree URI once, or an empty string while pending. */
    public String autarkTakePickedTree() {
        String uri = pendingTreeUri;
        pendingTreeUri = null;
        return uri == null ? "" : uri;
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_PICK_TREE && resultCode == RESULT_OK && data != null && data.getData() != null) {
            Uri uri = data.getData();
            try {
                int flags = data.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION
                        | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
                getContentResolver().takePersistableUriPermission(uri, flags);
            } catch (Exception ignored) {
            }
            pendingTreeUri = uri.toString();
        }
    }
}
