package top.fxqe.app;

import android.accessibilityservice.AccessibilityService;
import android.accessibilityservice.GestureDescription;
import android.graphics.Path;
import android.graphics.Rect;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.DisplayMetrics;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;

import org.json.JSONObject;

/**
 * FXQE 安卓被控端输入执行器（无障碍服务）：
 * - click/right click/scroll → dispatchGesture 手势；
 * - text/Backspace/Enter → 对当前焦点输入框执行 ACTION_SET_TEXT / IME Enter；
 * - Esc/Back、Home → 全局返回/主页。
 * 需要在系统无障碍设置里手动开启一次（应用无法静默开启）。
 */
public class FxqeAccessibilityService extends AccessibilityService {
    private static volatile FxqeAccessibilityService instance;
    private final Handler main = new Handler(Looper.getMainLooper());

    public static boolean isReady() { return instance != null; }

    @Override protected void onServiceConnected() {
        super.onServiceConnected();
        instance = this;
    }

    @Override public void onDestroy() {
        if (instance == this) instance = null;
        super.onDestroy();
    }

    @Override public void onAccessibilityEvent(AccessibilityEvent event) {}
    @Override public void onInterrupt() {}

    public static void dispatch(final JSONObject action) {
        final FxqeAccessibilityService s = instance;
        if (s == null || action == null) return;
        s.main.post(() -> { try { s.perform(action); } catch (Throwable ignored) {} });
    }

    private float[] screenSize() {
        DisplayMetrics dm = new DisplayMetrics();
        try {
            WindowManager wm = (WindowManager) getSystemService(WINDOW_SERVICE);
            wm.getDefaultDisplay().getRealMetrics(dm);
        } catch (Throwable t) {
            dm = getResources().getDisplayMetrics();
        }
        return new float[]{Math.max(1, dm.widthPixels), Math.max(1, dm.heightPixels)};
    }

    private void tap(float nx, float ny, long duration) {
        float[] sz = screenSize();
        float x = Math.max(0, Math.min(sz[0] - 1, nx * sz[0]));
        float y = Math.max(0, Math.min(sz[1] - 1, ny * sz[1]));
        Path p = new Path();
        p.moveTo(x, y);
        GestureDescription.StrokeDescription st = new GestureDescription.StrokeDescription(p, 0, Math.max(30, duration));
        dispatchGesture(new GestureDescription.Builder().addStroke(st).build(), null, null);
    }

    private void swipe(float x1, float y1, float x2, float y2, long ms) {
        float[] sz = screenSize();
        Path p = new Path();
        p.moveTo(x1 * sz[0], y1 * sz[1]);
        p.lineTo(x2 * sz[0], y2 * sz[1]);
        GestureDescription.StrokeDescription st = new GestureDescription.StrokeDescription(p, 0, ms);
        dispatchGesture(new GestureDescription.Builder().addStroke(st).build(), null, null);
    }

    private AccessibilityNodeInfo focusedEditable() {
        AccessibilityNodeInfo root;
        try { root = getRootInActiveWindow(); } catch (Throwable t) { return null; }
        if (root == null) return null;
        AccessibilityNodeInfo f = null;
        try { f = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT); } catch (Throwable ignored) {}
        if (f != null && (f.isEditable() || (f.getClassName() != null && f.getClassName().toString().contains("EditText")))) return f;
        return findEditable(root, 0);
    }

    private AccessibilityNodeInfo findEditable(AccessibilityNodeInfo n, int depth) {
        if (n == null || depth > 12) return null;
        CharSequence cls = n.getClassName();
        if (n.isEditable() || (cls != null && cls.toString().contains("EditText"))) return n;
        int count;
        try { count = Math.min(n.getChildCount(), 40); } catch (Throwable t) { return null; }
        for (int i = 0; i < count; i++) {
            AccessibilityNodeInfo c = null;
            try { c = n.getChild(i); } catch (Throwable ignored) {}
            AccessibilityNodeInfo r = findEditable(c, depth + 1);
            if (r != null) return r;
        }
        return null;
    }

    private void setNodeText(AccessibilityNodeInfo node, String text) {
        if (node == null) return;
        Bundle args = new Bundle();
        args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text == null ? "" : text);
        try { node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args); } catch (Throwable ignored) {}
    }

    private void perform(JSONObject a) {
        String action = a.optString("action");
        float x = (float) a.optDouble("x", 0.5);
        float y = (float) a.optDouble("y", 0.5);
        if ("click".equals(action)) {
            boolean right = "right".equals(a.optString("button", "left"));
            tap(x, y, right ? 620 : 55);
        } else if ("scroll".equals(action)) {
            int d = a.optInt("delta", 1);
            if (d >= 0) swipe(0.5f, 0.72f, 0.5f, 0.32f, 260); else swipe(0.5f, 0.32f, 0.5f, 0.72f, 260);
        } else if ("key".equals(action)) {
            String key = a.optString("key", "");
            AccessibilityNodeInfo f = focusedEditable();
            if ("Enter".equals(key) || "Return".equals(key)) {
                if (f != null) {
                    boolean done = false;
                    if (Build.VERSION.SDK_INT >= 30) { try { done = f.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.getId()); } catch (Throwable ignored) {} }
                    if (!done) { try { f.performAction(AccessibilityNodeInfo.ACTION_CLICK); } catch (Throwable ignored) {} }
                }
            } else if ("Backspace".equals(key)) {
                if (f != null) {
                    CharSequence old = f.getText();
                    String s = old == null ? "" : old.toString();
                    if (s.length() > 0) setNodeText(f, s.substring(0, s.offsetByCodePoints(s.length(), -1)));
                }
            } else if ("Escape".equals(key) || "Esc".equals(key)) {
                performGlobalAction(GLOBAL_ACTION_BACK);
            } else if ("Home".equals(key)) {
                performGlobalAction(GLOBAL_ACTION_HOME);
            } else if ("Tab".equals(key)) {
                AccessibilityNodeInfo root = null;
                try { root = getRootInActiveWindow(); } catch (Throwable ignored) {}
                if (root != null) { try { root.performAction(AccessibilityNodeInfo.ACTION_NEXT_AT_MOVEMENT_GRANULARITY); } catch (Throwable ignored) {} }
            } else if (key.length() == 1) {
                if (f != null) { CharSequence old = f.getText(); setNodeText(f, (old == null ? "" : old.toString()) + key); }
            }
        } else if ("text".equals(action)) {
            String t = a.optString("text", "");
            if (t.isEmpty()) return;
            AccessibilityNodeInfo f = focusedEditable();
            if (f != null) {
                CharSequence old = f.getText();
                setNodeText(f, (old == null ? "" : old.toString()) + t);
            }
        } else if ("down".equals(action)) {
            // 等待 up：简单点击序列由网页侧 click 完成，这里把 down 记录成轻点
            tap(x, y, 55);
        } else if ("move" .equals(action) || "move_rel".equals(action) || "up".equals(action)) {
            // 手势移动/抬起由 click/down 处理；此处无操作
        }
    }
}
