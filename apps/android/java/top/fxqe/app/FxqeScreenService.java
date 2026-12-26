package top.fxqe.app;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.Image;
import android.media.ImageReader;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.util.Base64;
import android.util.DisplayMetrics;
import android.view.WindowManager;

import org.json.JSONObject;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;

/**
 * FXQE 安卓被控端前台服务：
 * - MediaProjection + VirtualDisplay + ImageReader 抓屏，RGBA 帧通过 JNI 交给 Rust 内置引擎；
 * - 轮询 Rust 端命令队列：键鼠/文字交给 FxqeAccessibilityService，剪贴板读写走系统 ClipboardManager。
 * 不启动外部 RustDesk APK。
 */
public class FxqeScreenService extends Service {
    static { System.loadLibrary("fxqe"); }

    public static final String ACTION_START = "top.fxqe.app.START_SCREEN";
    public static final String ACTION_STOP = "top.fxqe.app.STOP_SCREEN";
    private static final String CHANNEL_ID = "fxqe_host";
    private static final int NOTIF_ID = 1001;

    private static native void nativeSetScreenFrame(byte[] rgba, int w, int h, int stride);
    private static native String nativePollHostAction();
    private static native void nativeHostResult(int id, boolean ok, String textB64);
    private static native void nativeSetHostState(boolean capture, boolean accessibility);

    private static volatile boolean running = false;
    public static boolean isRunning() { return running; }

    private HandlerThread thread;
    private Handler handler;
    private MediaProjection projection;
    private VirtualDisplay virtualDisplay;
    private ImageReader reader;
    private int capW = 720, capH = 1280;
    private volatile boolean loops = false;
    private int pollTick = 0;

    @Override public void onCreate() {
        super.onCreate();
        thread = new HandlerThread("fxqe-host");
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String act = intent != null ? intent.getAction() : ACTION_START;
        if (ACTION_STOP.equals(act)) { stopSelf(); return START_NOT_STICKY; }
        try {
            createChannel();
            Notification.Builder b = Build.VERSION.SDK_INT >= 26
                    ? new Notification.Builder(this, CHANNEL_ID)
                    : new Notification.Builder(this);
            PendingIntent pi = PendingIntent.getActivity(this, 0,
                    new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            b.setSmallIcon(android.R.drawable.ic_menu_view)
             .setContentTitle("FXQE 安卓被控端运行中")
             .setContentText("正在共享本机屏幕；可在 FXQE 弹窗中停止")
             .setOngoing(true)
             .setContentIntent(pi);
            Notification notif = b.build();
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION);
            } else {
                startForeground(NOTIF_ID, notif);
            }
            if (running) return START_STICKY;
            int resultCode = intent != null ? intent.getIntExtra("resultCode", 0) : 0;
            Intent data = intent != null ? intent.getParcelableExtra("data") : null;
            if (data == null) {
                stopSelf();
                return START_NOT_STICKY;
            }
            MediaProjectionManager mgr = (MediaProjectionManager) getSystemService(Context.MEDIA_PROJECTION_SERVICE);
            projection = mgr.getMediaProjection(resultCode, data);
            if (projection == null) { stopSelf(); return START_NOT_STICKY; }

            DisplayMetrics dm = new DisplayMetrics();
            WindowManager wm = (WindowManager) getSystemService(Context.WINDOW_SERVICE);
            wm.getDefaultDisplay().getRealMetrics(dm);
            int dw = Math.max(1, dm.widthPixels), dh = Math.max(1, dm.heightPixels);
            float scale = Math.min(1f, 1280f / Math.max(dw, dh));
            capW = Math.max(1, Math.round(dw * scale));
            capH = Math.max(1, Math.round(dh * scale));
            reader = ImageReader.newInstance(capW, capH, android.graphics.PixelFormat.RGBA_8888, 2);
            virtualDisplay = projection.createVirtualDisplay("fxqe-host", capW, capH, dm.densityDpi,
                    DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, reader.getSurface(), null, handler);
            projection.registerCallback(new MediaProjection.Callback() {
                @Override public void onStop() { stopSelf(); }
            }, handler);

            running = true;
            loops = true;
            nativeSetHostState(true, FxqeAccessibilityService.isReady());
            handler.post(captureLoop);
            handler.post(pollLoop);
            return START_STICKY;
        } catch (Throwable t) {
            running = false;
            nativeSetHostState(false, FxqeAccessibilityService.isReady());
            stopSelf();
            return START_NOT_STICKY;
        }
    }

    private void createChannel() {
        if (Build.VERSION.SDK_INT < 26) return;
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        NotificationChannel ch = new NotificationChannel(CHANNEL_ID, "FXQE 被控端", NotificationManager.IMPORTANCE_LOW);
        ch.setDescription("安卓屏幕共享与远控输入");
        nm.createNotificationChannel(ch);
    }

    private final Runnable captureLoop = new Runnable() {
        @Override public void run() {
            if (!loops || reader == null) return;
            Image img = null;
            try {
                img = reader.acquireLatestImage();
                if (img != null) {
                    Image.Plane p = img.getPlanes()[0];
                    ByteBuffer buf = p.getBuffer();
                    int rowStride = p.getRowStride();
                    int pixStride = p.getPixelStride();
                    int w = img.getWidth(), h = img.getHeight();
                    buf.rewind();
                    if (pixStride == 4) {
                        byte[] raw = new byte[Math.max(buf.remaining(), rowStride * h)];
                        int n = Math.min(raw.length, buf.remaining());
                        buf.get(raw, 0, n);
                        nativeSetScreenFrame(raw, w, h, rowStride);
                    } else {
                        // 少见的非 4 字节像素步长：逐像素打包成 RGBA8888
                        byte[] raw = new byte[w * h * 4];
                        int base = buf.position();
                        for (int y = 0; y < h; y++) {
                            for (int x = 0; x < w; x++) {
                                int si = base + y * rowStride + x * pixStride;
                                int di = (y * w + x) * 4;
                                raw[di] = buf.get(Math.min(si, buf.limit() - 1));
                                raw[di + 1] = buf.get(Math.min(si + 1, buf.limit() - 1));
                                raw[di + 2] = buf.get(Math.min(si + 2, buf.limit() - 1));
                                raw[di + 3] = (byte) 255;
                            }
                        }
                        nativeSetScreenFrame(raw, w, h, w * 4);
                    }
                }
            } catch (Throwable ignored) {
            } finally {
                if (img != null) { try { img.close(); } catch (Throwable ignored) {} }
            }
            if (loops) handler.postDelayed(this, 420);
        }
    };

    private final Runnable pollLoop = new Runnable() {
        @Override public void run() {
            if (!loops) return;
            try {
                if ((pollTick++ % 20) == 0) nativeSetHostState(running, FxqeAccessibilityService.isReady());
                String b64 = nativePollHostAction();
                if (b64 != null) {
                    try {
                        byte[] raw = Base64.decode(b64, Base64.NO_WRAP);
                        JSONObject cmd = new JSONObject(new String(raw, StandardCharsets.UTF_8));
                        handleCommand(cmd);
                    } catch (Throwable ignored) {}
                }
            } catch (Throwable ignored) {}
            if (loops) handler.postDelayed(this, 35);
        }
    };

    private void handleCommand(JSONObject cmd) {
        String type = cmd.optString("type");
        if ("input".equals(type)) {
            JSONObject action = cmd.optJSONObject("action");
            if (action != null) FxqeAccessibilityService.dispatch(action);
            return;
        }
        int id = cmd.optInt("id", 0);
        if ("clip_get".equals(type)) {
            try {
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                String text = "";
                if (cm != null && cm.hasPrimaryClip()) {
                    ClipData clip = cm.getPrimaryClip();
                    if (clip != null && clip.getItemCount() > 0) {
                        CharSequence cs = clip.getItemAt(0).coerceToText(this);
                        if (cs != null) text = cs.toString();
                    }
                }
                deliver(id, true, text);
            } catch (Throwable t) { deliver(id, false, String.valueOf(t.getMessage())); }
        } else if ("clip_set".equals(type)) {
            try {
                String text = cmd.optString("text", "");
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm == null) throw new IllegalStateException("系统剪贴板不可用");
                cm.setPrimaryClip(ClipData.newPlainText("fxqe", text));
                deliver(id, true, "");
            } catch (Throwable t) { deliver(id, false, String.valueOf(t.getMessage())); }
        }
    }

    private void deliver(int id, boolean ok, String text) {
        String b64 = Base64.encodeToString((text == null ? "" : text).getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP);
        nativeHostResult(id, ok, b64);
    }

    @Override public void onDestroy() {
        loops = false;
        running = false;
        try { nativeSetHostState(false, FxqeAccessibilityService.isReady()); } catch (Throwable ignored) {}
        if (handler != null) handler.removeCallbacksAndMessages(null);
        try { if (virtualDisplay != null) virtualDisplay.release(); } catch (Throwable ignored) {}
        try { if (projection != null) projection.stop(); } catch (Throwable ignored) {}
        try { if (reader != null) reader.close(); } catch (Throwable ignored) {}
        virtualDisplay = null; projection = null; reader = null;
        if (thread != null) thread.quitSafely();
        super.onDestroy();
    }
}
