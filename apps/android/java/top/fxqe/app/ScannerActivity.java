package top.fxqe.app;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.hardware.Camera;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.MultiFormatReader;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.Result;
import com.google.zxing.common.HybridBinarizer;

import java.util.ArrayList;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;

/**
 * 应用内扫一扫：相机预览 + ZXing 解码二维码。
 * 识别成功后把文本放在 Intent extra "text" 返回给 MainActivity。
 */
public class ScannerActivity extends Activity implements android.view.SurfaceHolder.Callback {
    public static final String EXTRA_TEXT = "text";
    private static final int REQ_CAM = 91;

    private FrameLayout root;
    private android.view.SurfaceView sv;
    private TextView tip;
    private Camera camera;
    private final MultiFormatReader reader = new MultiFormatReader();
    private final Handler ui = new Handler(Looper.getMainLooper());
    private boolean decoding = false;
    private int frameCount = 0;
    private boolean done = false;
    private boolean surfaceReady = false;

    @Override
    protected void onCreate(Bundle b) {
        super.onCreate(b);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

        Map<DecodeHintType, Object> hints = new EnumMap<>(DecodeHintType.class);
        List<BarcodeFormat> fmts = new ArrayList<>();
        fmts.add(BarcodeFormat.QR_CODE);
        hints.put(DecodeHintType.POSSIBLE_FORMATS, fmts);
        hints.put(DecodeHintType.TRY_HARDER, Boolean.TRUE);
        hints.put(DecodeHintType.CHARACTER_SET, "UTF-8");
        reader.setHints(hints);

        root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        sv = new android.view.SurfaceView(this);
        root.addView(sv, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        sv.getHolder().addCallback(this);

        // 取景框提示
        TextView frame = new TextView(this);
        frame.setText("将二维码放入框内\n扫一扫即可加好友 / 加群");
        frame.setTextColor(Color.WHITE);
        frame.setTextSize(15);
        frame.setGravity(Gravity.CENTER);
        frame.setBackgroundColor(0x66000000);
        int pad = dp(14);
        frame.setPadding(pad, pad, pad, pad);
        FrameLayout.LayoutParams fp = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER);
        root.addView(frame, fp);

        tip = new TextView(this);
        tip.setText("FXQE 扫一扫");
        tip.setTextColor(Color.WHITE);
        tip.setTextSize(17);
        tip.setPadding(dp(16), dp(18), dp(16), dp(8));
        tip.setBackgroundColor(0x99000000);
        root.addView(tip, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP));

        Button cancel = new Button(this);
        cancel.setText("取消");
        cancel.setOnClickListener(v -> { setResult(RESULT_CANCELED); finish(); });
        FrameLayout.LayoutParams bp = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        bp.setMargins(0, 0, 0, dp(28));
        root.addView(cancel, bp);

        setContentView(root);
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.CAMERA}, REQ_CAM);
        }
    }

    private int dp(int v) { return (int) (v * getResources().getDisplayMetrics().density); }

    @Override
    public void onRequestPermissionsResult(int req, String[] perms, int[] res) {
        super.onRequestPermissionsResult(req, perms, res);
        if (req == REQ_CAM) {
            if (res.length > 0 && res[0] == PackageManager.PERMISSION_GRANTED) {
                if (surfaceReady) openCamera();
            } else {
                toast("没有相机权限，无法扫一扫；可以在上一页用「从相册识别」");
                setResult(RESULT_CANCELED);
                finish();
            }
        }
    }

    @Override public void surfaceCreated(android.view.SurfaceHolder holder) {
        surfaceReady = true;
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) openCamera();
    }
    @Override public void surfaceChanged(android.view.SurfaceHolder holder, int format, int width, int height) { }
    @Override public void surfaceDestroyed(android.view.SurfaceHolder holder) { releaseCamera(); }

    private void openCamera() {
        if (camera != null || done) return;
        try {
            camera = Camera.open();
            if (camera == null) { toast("没有可用相机，请用「从相册识别」"); return; }
            Camera.CameraInfo info = new Camera.CameraInfo();
            Camera.getCameraInfo(0, info);
            int deg = info.orientation;
            camera.setDisplayOrientation(deg);
            Camera.Parameters p = camera.getParameters();
            try {
                List<Camera.Size> sizes = p.getSupportedPreviewSizes();
                Camera.Size best = null;
                for (Camera.Size s : sizes) {
                    if (s.width >= 800 && s.width <= 1600 && Math.abs((double) s.width / s.height - 4.0 / 3.0) < 0.2) {
                        if (best == null || s.width < best.width) best = s;
                    }
                }
                if (best == null && sizes != null && !sizes.isEmpty()) best = sizes.get(0);
                if (best != null) p.setPreviewSize(best.width, best.height);
                List<Integer> fmts = p.getSupportedPreviewFormats();
                if (fmts != null && fmts.contains(android.graphics.ImageFormat.NV21)) p.setPreviewFormat(android.graphics.ImageFormat.NV21);
                p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
            } catch (Throwable ignored) {}
            try { camera.setParameters(p); } catch (Throwable ignored) {}
            camera.setPreviewDisplay(sv.getHolder());
            camera.setPreviewCallback((data, cam) -> onFrame(data, cam));
            camera.startPreview();
        } catch (Throwable t) {
            releaseCamera();
            toast("相机打开失败：" + t.getMessage() + "（可用「从相册识别」）");
        }
    }

    private void releaseCamera() {
        if (camera != null) {
            try { camera.setPreviewCallback(null); } catch (Throwable ignored) {}
            try { camera.stopPreview(); } catch (Throwable ignored) {}
            try { camera.release(); } catch (Throwable ignored) {}
            camera = null;
        }
    }

    private void onFrame(byte[] data, Camera cam) {
        if (done || decoding) return;
        frameCount++;
        if (frameCount % 4 != 0) return; // 每 4 帧解一次，降低 CPU 占用
        decoding = true;
        final Camera.Size sz = cam.getParameters().getPreviewSize();
        new Thread(() -> {
            String txt = null;
            try {
                PlanarYUVLuminanceSource src = new PlanarYUVLuminanceSource(data, sz.width, sz.height, 0, 0, sz.width, sz.height, false);
                BinaryBitmap bmp = new BinaryBitmap(new HybridBinarizer(src));
                Result r = reader.decodeWithState(bmp);
                if (r != null) txt = r.getText();
            } catch (Throwable ignored) {
            } finally {
                reader.reset();
                decoding = false;
            }
            final String out = txt;
            if (out != null && !out.isEmpty()) {
                ui.post(() -> {
                    if (done) return;
                    done = true;
                    releaseCamera();
                    Intent it = new Intent();
                    it.putExtra(EXTRA_TEXT, out);
                    setResult(RESULT_OK, it);
                    finish();
                });
            }
        }, "fxqe-scan").start();
    }

    private void toast(String t) { Toast.makeText(this, t, Toast.LENGTH_SHORT).show(); }

    @Override protected void onPause() {
        super.onPause();
        releaseCamera();
    }

    @Override protected void onDestroy() {
        done = true;
        releaseCamera();
        super.onDestroy();
    }
}
