package top.fxqe.app;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.widget.ImageView;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.database.Cursor;
import android.provider.OpenableColumns;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.method.LinkMovementMethod;
import android.text.style.ClickableSpan;
import android.text.style.UnderlineSpan;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import android.widget.FrameLayout;
import android.webkit.JavascriptInterface;
import android.content.pm.PackageManager;
import android.Manifest;
import android.media.projection.MediaProjectionManager;
import android.os.Build;
import android.text.InputType;
import android.view.Window;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.MultiFormatReader;
import com.google.zxing.RGBLuminanceSource;
import com.google.zxing.Result;
import com.google.zxing.common.HybridBinarizer;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.EnumMap;

/**
 * FXQE 安卓壳：应用内原生界面（纯 Android 控件，不依赖 WebView / 浏览器）。
 * 与 Windows 原生窗口功能对齐：好友/群聊/节点三视图，加好友（二维码/ID/地址）、加群、建群、
 * 节点清单添加与探测、一次性邀请码、汇聚设置、同步、昵称、帮助、复制我的 ID。
 * 数据全部来自本进程内 127.0.0.1 上的界面服务 HTTP 接口。
 *
 * 启动口令：每次打开都必须输入密码（不在手机里保存密码），
 * 首次使用则设置密码（输入两次）；身份私钥由该密码加密保存在本机。
 */
public class MainActivity extends Activity {
    static { System.loadLibrary("fxqe"); }

    // 返回值：> 0 实际界面端口；-1 身份/存储失败；-2 密码错误；-3 界面端口绑不上；-4 数据目录为空
    private static native int nativeStart(String home, String password, int p2pPort, int uiPort, String libDir);
    private static native String nativeVersion();

    private static final int C_BG = Color.parseColor("#0E1116");
    private static final int C_PANEL = Color.parseColor("#161B22");
    private static final int C_LINE = Color.parseColor("#252C37");
    private static final int C_TEXT = Color.parseColor("#E6E9EF");
    private static final int C_SUB = Color.parseColor("#8B95A5");
    private static final int C_BRAND = Color.parseColor("#4C8DFF");
    private static final int C_SOFT = Color.parseColor("#1B2A44");

    private int uiPort = 8737;
    private static final int REQ_MEDIA_PROJECTION = 706;
    private boolean uiBuilt = false;
    private String pendingPwd = "";

    private final Handler ui = new Handler(Looper.getMainLooper());
    private final List<String> items = new ArrayList<>();
    private final List<String> itemKeys = new ArrayList<>();
    private final List<Integer> itemKinds = new ArrayList<>();
    private JSONArray friends = new JSONArray();
    private JSONArray groups = new JSONArray();
    private JSONArray nodes = new JSONArray();
    private final Map<String, String> probeState = new HashMap<>();
    private final Map<String, Object> probeRtt = new HashMap<>();

    private int tab = 0;
    private boolean foreground = true;
    private boolean pollRunning = false;
    private String myId = "";
    private String myName = "";
    private String myQr = "";
    private String conv = "";
    private int convKind = 0;
    private String lastSig = "";
    private String lastChat = "";

    private TextView hintView;
    private TextView titleView;
    private TextView chatView;
    private LinearLayout quickRow;
    private ListView listView;
    private EditText input;
    private ScrollView scroll;
    private ArrayAdapter<String> adapter;
    private final TextView[] tabViews = new TextView[3];
    private TextView topAddView;
    private String pendingScanAction = "";
    private static final int REQ_SCAN = 700;
    private static final int REQ_GALLERY = 701;
    private static final int REQ_SEND_MEDIA = 702;
    private static final int REQ_SAVE_FILE = 703;
    private static final int REQ_SHARE_UPLOAD = 704;

    private String dataDir() { return getFilesDir().getAbsolutePath() + "/fxqe"; }

    /** 追加一行启动/异常日志到 files/fxqe/boot.log，方便排查闪退 */
    private void blog(String msg) {
        try {
            java.io.File dir = new java.io.File(dataDir());
            dir.mkdirs();
            java.io.FileWriter fw = new java.io.FileWriter(new java.io.File(dir, "boot.log"), true);
            fw.write(new java.text.SimpleDateFormat("MM-dd HH:mm:ss", java.util.Locale.US).format(new java.util.Date()) + " " + msg + "\n");
            fw.close();
        } catch (Throwable ignored) {}
    }

    private String tailLog() {
        try {
            java.io.File f = new java.io.File(dataDir(), "boot.log");
            if (!f.exists()) return "";
            java.io.RandomAccessFile raf = new java.io.RandomAccessFile(f, "r");
            long len = raf.length();
            int n = (int) Math.min(len, 1200);
            raf.seek(len - n);
            byte[] b = new byte[n];
            raf.readFully(b);
            raf.close();
            return new String(b, "UTF-8");
        } catch (Throwable t) { return ""; }
    }

    /** 真正退出应用：连进程一起结束，避免后台线程残留影响下一次启动 */
    private void exitApp() {
        blog("exitApp requested");
        finish();
        try { android.os.Process.killProcess(android.os.Process.myPid()); } catch (Throwable ignored) {}
    }

    private interface Cb { void on(JSONObject o); }

    // ------------------------------------------------------------------
    // 启动与口令
    // ------------------------------------------------------------------
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Thread.setDefaultUncaughtExceptionHandler((th, e) -> {
            blog("UNCAUGHT " + th.getName() + " " + android.util.Log.getStackTraceString(e));
            try { Thread.sleep(150); } catch (Throwable ignored) {}
            android.os.Process.killProcess(android.os.Process.myPid());
        });
        blog("---- onCreate pid=" + android.os.Process.myPid() + " ----");
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        SharedPreferences sp = getSharedPreferences("fxqe", MODE_PRIVATE);
        // 旧版本曾把密码明文存在 SharedPreferences；现在一律不保存密码，每次都问
        if (sp.contains("pwd")) sp.edit().remove("pwd").apply();
        boolean hasIdentity = new File(dataDir(), "identity.keystore.json").exists();
        // 启动时不再显示开发者信息卡；同一张卡只在「更多 → 帮助」里显示
        askPassword(hasIdentity);
    }

    private static String md5less(String s) { return s; }

    /** 首次：设置密码（输两次）；之后每次启动：输入密码 */
    private void askPassword(boolean hasIdentity) {
        final boolean first = !hasIdentity;
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        final int pad = dp(18);
        box.setPadding(pad, dp(8), pad, 0);

        TextView tip = new TextView(this);
        tip.setText(first
            ? "首次使用：设置本机启动密码（至少 6 位）。\n它同时用于加密你的身份私钥，忘记无法找回。"
            : "输入启动密码。密码只用于本机解密身份私钥，不会被保存。");
        tip.setTextColor(C_SUB);
        tip.setTextSize(13);
        tip.setLineSpacing(dp(2), 1.1f);
        box.addView(tip);

        final EditText p1 = new EditText(this);
        p1.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        p1.setHint(first ? "设置密码（至少 6 位）" : "启动密码");
        p1.setSingleLine(true);
        p1.setHintTextColor(C_SUB);
        p1.setTextColor(C_TEXT);
        box.addView(p1, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        final EditText p2 = new EditText(this);
        if (first) {
            p2.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            p2.setHint("再输入一次确认");
            p2.setSingleLine(true);
            p2.setHintTextColor(C_SUB);
            p2.setTextColor(C_TEXT);
            box.addView(p2, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }

        final AlertDialog dlg = new AlertDialog.Builder(this)
            .setTitle(first ? "FXQE · 设置启动密码" : "FXQE · 输入启动密码")
            .setView(box)
            .setCancelable(false)
            .setPositiveButton(first ? "设置并进入" : "进入", null)
            .setNegativeButton("退出", (d, w) -> exitApp())
            .create();
        dlg.setOnShowListener(d -> dlg.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            String v1 = p1.getText().toString();
            if (v1.length() < 6) { toast("密码至少 6 位"); return; }
            if (first) {
                String v2 = p2.getText().toString();
                if (!v1.equals(v2)) { toast("两次输入的密码不一致"); p2.setText(""); return; }
            }
            dlg.dismiss();
            boot(v1);
        }));
        dlg.show();
    }

    private void passwordWrongDialog() {
        new AlertDialog.Builder(this)
            .setTitle("FXQE")
            .setMessage("密码错误，无法解密本机身份。请重新输入。")
            .setCancelable(false)
            .setPositiveButton("重新输入", (d, w) -> askPassword(true))
            .setNegativeButton("退出", (d, w) -> exitApp())
            .show();
    }

    private TextView statusView;

    /** 显示一个纯文本状态页（启动中 / 出错），可选「重试 / 换密码」按钮 */
    private void showStatus(String title, String detail, boolean withRetry) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setGravity(Gravity.CENTER_HORIZONTAL);
        box.setBackgroundColor(C_BG);
        int pad = dp(24);
        box.setPadding(pad, pad, pad, pad);
        statusView = new TextView(this);
        statusView.setText(title + (detail == null || detail.isEmpty() ? "" : "\n\n" + detail));
        statusView.setTextColor(Color.WHITE);
        statusView.setTextSize(16);
        statusView.setLineSpacing(6, 1.1f);
        statusView.setGravity(Gravity.CENTER_HORIZONTAL);
        box.addView(statusView);
        if (withRetry) {
            Button retry = new Button(this);
            retry.setText("重试");
            retry.setOnClickListener(v -> boot(pendingPwd));
            box.addView(retry);
            Button re = new Button(this);
            re.setText("重新输入密码");
            re.setOnClickListener(v -> askPassword(true));
            box.addView(re);
        }
        setContentView(box);
    }

    private void boot(final String pwd) {
        pendingPwd = pwd;
        showStatus("正在启动 FXQE…", "", false);
        Runnable task = () -> {
            int rc;
            try {
                blog("nativeStart begin");
                String libDir = "";
                try { libDir = getApplicationInfo().nativeLibraryDir; } catch (Throwable ignored) {}
                rc = nativeStart(dataDir(), pwd, 12000, 8737, libDir);
                blog("nativeStart returned " + rc);
            } catch (Throwable t) {
                blog("nativeStart threw " + android.util.Log.getStackTraceString(t));
                rc = -99;
            }
            final int r = rc;
            runOnUiThread(() -> onStarted(r));
        };
        // 给启动线程 32MB 栈（安卓 Java 线程默认只有 1MB，ML-DSA-87 加载密钥会栈溢出）
        ThreadGroup g = Thread.currentThread().getThreadGroup();
        new Thread(g, task, "fxqe-boot", 32L * 1024 * 1024).start();
    }

    private void onStarted(int rc) {
        try {
            handleStarted(rc);
            return;
        } catch (Throwable t) {
            blog("onStarted exception " + android.util.Log.getStackTraceString(t));
            showStatus("FXQE 启动失败", "界面初始化异常：" + t + "\n\n" + tailLog(), true);
        }
    }

    private void handleStarted(int rc) {
        if (rc > 0) {
            uiPort = rc;
            // 安卓端只保留原生界面（不再内嵌 WebView / 网页）
            blog("building native ui on port " + uiPort);
            buildUi();
            startPolling();
            blog("ui ready");
            return;
        }
        if (rc == -2) {
            pendingPwd = "";
            blog("password wrong");
            passwordWrongDialog();
            return;
        }
        String msg;
        switch (rc) {
            case -1: msg = "身份或数据库初始化失败"; break;
            case -3: msg = "界面端口被占用，启动失败"; break;
            case -4: msg = "数据目录不可用"; break;
            default: msg = "启动异常（代码 " + rc + "）"; break;
        }
        blog("startup failed rc=" + rc + " " + msg);
        showStatus("FXQE 启动失败", msg + "\n可以点重试，或到 设置→应用→FXQE→存储 里清除数据。\n\n最近日志：\n" + tailLog(), true);
    }

    @Override
    protected void onResume() {
        super.onResume();
        foreground = true;
        if (uiBuilt) {
            lastSig = "";
            refresh();
        }
    }

    @Override
    protected void onPause() {
        // 退到后台停止轮询，省电省流量
        foreground = false;
        super.onPause();
    }

    // ------------------------------------------------------------------
    // 本机 HTTP 客户端
    // ------------------------------------------------------------------
    private String apiTokenCache = null;
    /** 读取界面服务写入 <home>/api_token 的一次性访问令牌（b3.5.0 本机接口鉴权） */
    private String apiToken() {
        if (apiTokenCache != null && !apiTokenCache.isEmpty()) return apiTokenCache;
        try {
            java.io.File f = new java.io.File(dataDir(), "api_token");
            if (f.isFile()) {
                byte[] b = java.nio.file.Files.readAllBytes(f.toPath());
                apiTokenCache = new String(b, "UTF-8").trim();
            }
        } catch (Throwable t) { /* 文件尚未写出：下次重试 */ }
        return apiTokenCache == null ? "" : apiTokenCache;
    }

    private void api(final String method, final String path, final JSONObject body, final Cb cb) {
        new Thread(() -> {
            JSONObject res = null;
            HttpURLConnection c = null;
            try {
                URL u = new URL("http://127.0.0.1:" + uiPort + path);
                c = (HttpURLConnection) u.openConnection();
                c.setConnectTimeout(4000);
                c.setReadTimeout(120000);
                c.setRequestMethod(method);
                c.setUseCaches(false);
                String tk = apiToken();
                if (!tk.isEmpty()) c.setRequestProperty("X-FXQE-Token", tk);
                c.setRequestProperty("X-FXQE-Confirm", "1");
                if (body != null) {
                    c.setDoOutput(true);
                    c.setRequestProperty("Content-Type", "application/json");
                }
                c.connect();
                if (body != null) {
                    OutputStream os = c.getOutputStream();
                    os.write(body.toString().getBytes("UTF-8"));
                    os.close();
                }
                InputStream is = c.getInputStream();
                ByteArrayOutputStream bo = new ByteArrayOutputStream();
                byte[] buf = new byte[8192];
                int n;
                while ((n = is.read(buf)) > 0) bo.write(buf, 0, n);
                is.close();
                res = new JSONObject(new String(bo.toByteArray(), "UTF-8"));
            } catch (Throwable t) {
                res = null;
            } finally {
                if (c != null) c.disconnect();
            }
            final JSONObject r = res;
            ui.post(() -> {
                try { cb.on(r); }
                catch (Throwable t) { blog("api callback error " + path + " " + android.util.Log.getStackTraceString(t)); }
            });
        }, "fxqe-api").start();
    }

    private static String jstr(JSONObject o, String k) {
        if (o == null) return "";
        String s = o.optString(k, "");
        return s == null || s.equals("null") ? "" : s;
    }

    private static boolean jbool(JSONObject o, String k) {
        return o != null && o.optBoolean(k, false);
    }

    // ------------------------------------------------------------------
    // 原生界面
    // ------------------------------------------------------------------
    private int dp(int v) { return (int) (v * getResources().getDisplayMetrics().density); }

    private TextView textBtn(String label, int textColor, int bg) {
        TextView t = new TextView(this);
        t.setText(label);
        t.setTextColor(textColor);
        t.setTextSize(14);
        t.setGravity(Gravity.CENTER);
        t.setPadding(dp(10), dp(7), dp(10), dp(7));
        if (bg != 0) {
            GradientDrawable g = new GradientDrawable();
            g.setColor(bg);
            g.setCornerRadius(dp(8));
            t.setBackground(g);
        }
        return t;
    }

    private void buildUi() {
        if (uiBuilt) return;
        uiBuilt = true;

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(C_BG);

        // 顶栏：logo + 三个标签 + 添加 + 更多
        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(8), dp(6), dp(8), dp(6));
        top.setBackgroundColor(C_PANEL);
        TextView logo = new TextView(this);
        logo.setText("FXQE");
        logo.setTextColor(C_TEXT);
        logo.setTextSize(15);
        logo.setPadding(0, 0, dp(4), 0);
        logo.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        top.addView(logo, lp(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        String[] names = {"好友", "群聊", "节点"};
        for (int i = 0; i < 3; i++) {
            final int idx = i;
            TextView t = textBtn(names[i], C_SUB, 0);
            t.setTextSize(13);
            t.setSingleLine(true);
            t.setPadding(dp(3), dp(8), dp(3), dp(8));
            t.setOnClickListener(v -> switchTab(idx));
            tabViews[i] = t;
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            p.setMargins(dp(1), 0, dp(1), 0);
            top.addView(t, p);
        }
        topAddView = textBtn("＋ 好友", Color.WHITE, C_BRAND);
        topAddView.setTextSize(13);
        topAddView.setSingleLine(true);
        topAddView.setPadding(dp(8), dp(7), dp(8), dp(7));
        topAddView.setOnClickListener(v -> primaryAddForTab());
        top.addView(topAddView, lp(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        TextView more = textBtn("更多", C_TEXT, C_SOFT);
        more.setOnClickListener(v -> showMore());
        LinearLayout.LayoutParams mp = lp(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mp.setMargins(dp(6), 0, 0, 0);
        top.addView(more, mp);
        root.addView(top, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // 快捷操作行（随标签变化，显眼可见）
        quickRow = new LinearLayout(this);
        quickRow.setOrientation(LinearLayout.HORIZONTAL);
        quickRow.setPadding(dp(8), dp(6), dp(8), dp(2));
        quickRow.setBackgroundColor(C_PANEL);
        root.addView(quickRow, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // 会话标题
        titleView = new TextView(this);
        titleView.setText("选一个好友或群开始聊");
        titleView.setTextColor(C_SUB);
        titleView.setTextSize(13);
        titleView.setPadding(dp(14), dp(6), dp(14), dp(4));
        root.addView(titleView, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // 列表
        listView = new ListView(this);
        listView.setBackgroundColor(C_PANEL);
        listView.setDivider(new android.graphics.drawable.ColorDrawable(C_LINE));
        listView.setDividerHeight(1);
        adapter = new ArrayAdapter<String>(this, android.R.layout.simple_list_item_1, items) {
            @Override
            public View getView(int position, View convertView, ViewGroup parent) {
                TextView tv = (TextView) super.getView(position, convertView, parent);
                tv.setTextColor(C_TEXT);
                tv.setTextSize(15);
                tv.setPadding(dp(14), dp(12), dp(14), dp(12));
                return tv;
            }
        };
        listView.setAdapter(adapter);
        listView.setOnItemClickListener((parent, view, pos, id) -> {
            if (pos < 0 || pos >= itemKeys.size()) return;
            String k = itemKeys.get(pos);
            if (k.isEmpty()) return;
            int kind = itemKinds.get(pos);
            if (kind == 3) {
                nodeDialog(k);
                return;
            }
            conv = k;
            convKind = kind;
            lastChat = "";
            titleView.setText("当前会话：" + items.get(pos));
            titleView.setTextColor(C_TEXT);
            loadMessages();
        });
        listView.setOnItemLongClickListener((parent, view, pos, id) -> {
            if (pos < 0 || pos >= itemKeys.size()) return false;
            if (itemKinds.get(pos) == 2) { groupQrDialog(itemKeys.get(pos)); return true; }
            if (itemKinds.get(pos) == 1) {
                String pid = itemKeys.get(pos);
                for (int i = 0; i < friends.length(); i++) {
                    JSONObject f = friends.optJSONObject(i);
                    if (f != null && pid.equals(jstr(f, "peer_id"))) {
                        toast("对方地址：" + jstr(f, "addr") + "；要加好友让对方点「我的二维码」给你扫");
                        return true;
                    }
                }
            }
            return false;
        });
        root.addView(listView, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 0.36f));

        // 消息区
        scroll = new ScrollView(this);
        scroll.setBackgroundColor(C_BG);
        chatView = new TextView(this);
        chatView.setTextColor(C_TEXT);
        chatView.setTextSize(15);
        chatView.setLineSpacing(dp(3), 1.15f);
        chatView.setPadding(dp(14), dp(10), dp(14), dp(10));
        chatView.setMovementMethod(LinkMovementMethod.getInstance());
        chatView.setText("还没有消息。");
        scroll.addView(chatView, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        root.addView(scroll, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 0.64f));

        // 输入行
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(8), dp(6), dp(8), dp(8));
        bar.setBackgroundColor(C_PANEL);
        input = new EditText(this);
        input.setHint("输入消息");
        input.setHintTextColor(C_SUB);
        input.setTextColor(C_TEXT);
        input.setTextSize(15);
        input.setSingleLine(true);
        input.setImeOptions(EditorInfo.IME_ACTION_SEND);
        input.setInputType(InputType.TYPE_CLASS_TEXT);
        input.setOnEditorActionListener((v, actionId, event) -> {
            if (actionId == EditorInfo.IME_ACTION_SEND || actionId == EditorInfo.IME_ACTION_DONE) {
                doSend();
                return true;
            }
            return false;
        });
        TextView pickImg = textBtn("🖼", C_TEXT, C_SOFT);
        pickImg.setPadding(dp(8), dp(8), dp(8), dp(8));
        pickImg.setOnClickListener(v -> pickSendMedia("image/*"));
        bar.addView(pickImg);
        TextView pickVid = textBtn("🎬", C_TEXT, C_SOFT);
        pickVid.setPadding(dp(8), dp(8), dp(8), dp(8));
        pickVid.setOnClickListener(v -> pickSendMedia("video/*"));
        bar.addView(pickVid);
        TextView pickEmo = textBtn("😀", C_TEXT, C_SOFT);
        pickEmo.setPadding(dp(8), dp(8), dp(8), dp(8));
        pickEmo.setOnClickListener(v -> emojiDialog());
        bar.addView(pickEmo);
        bar.addView(input, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView send = textBtn("发送", Color.WHITE, C_BRAND);
        send.setPadding(dp(18), dp(10), dp(18), dp(10));
        send.setOnClickListener(v -> doSend());
        LinearLayout.LayoutParams sp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        sp.setMargins(dp(8), 0, 0, 0);
        bar.addView(send, sp);
        root.addView(bar, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // 底部小字：我的 ID（点一下复制）
        hintView = new TextView(this);
        hintView.setTextColor(C_SUB);
        hintView.setTextSize(11);
        hintView.setPadding(dp(14), dp(2), dp(14), dp(6));
        hintView.setBackgroundColor(C_PANEL);
        hintView.setText("我的网络 ID：…");
        hintView.setOnClickListener(v -> copyText(myId, "已复制我的网络 ID"));
        root.addView(hintView, lp(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        setContentView(root);
        try {
            switchTab(0);
            loadMe();
        } catch (Throwable t) {
            blog("buildUi post error " + android.util.Log.getStackTraceString(t));
        }
    }

    private static LinearLayout.LayoutParams lp(int w, int h) {
        return new LinearLayout.LayoutParams(w, h);
    }

    private void toast(String t) {
        Toast.makeText(this, t, Toast.LENGTH_SHORT).show();
    }

    private void copyText(String text, String okMsg) {
        if (TextUtils.isEmpty(text)) return;
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        cm.setPrimaryClip(ClipData.newPlainText("fxqe", text));
        toast(okMsg);
    }

    private void loadMe() {
        api("GET", "/api/me", null, r -> {
            if (r != null && r.optBoolean("ok")) {
                myId = jstr(r, "peer_id");
                myName = jstr(r, "name");
                myQr = jstr(r, "friend_qr");
                if (hintView != null) {
                    hintView.setText("我的网络 ID：" + myId + "（点我复制）· " + myName + " · 端口 " + uiPort);
                }
            }
        });
    }

    private void setQuickActions(String[][] actions) {
        quickRow.removeAllViews();
        for (String[] a : actions) {
            final String label = a[0];
            final String act = a[1];
            TextView b = textBtn(label, C_TEXT, C_SOFT);
            b.setTextSize(13);
            b.setOnClickListener(v -> runAction(act));
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            p.setMargins(dp(3), 0, dp(3), 0);
            quickRow.addView(b, p);
        }
    }

    private void runAction(String act) {
        switch (act) {
            case "add_friend": addFriendDialog(); break;
            case "my_card": myCardDialog(); break;
            case "invite": inviteDialog(); break;
            case "add_group": addGroupDialog(); break;
            case "new_group": createGroupDialog(); break;
            case "add_node": addNodeDialog(); break;
            case "probe_nodes": probeNodes(); break;
            default: break;
        }
    }

    private void primaryAddForTab() {
        if (tab == 0) addFriendDialog();
        else if (tab == 1) addGroupDialog();
        else addNodeDialog();
    }

    private void switchTab(int t) {
        tab = t;
        String[] names = {"好友", "群聊", "节点"};
        for (int i = 0; i < 3; i++) {
            tabViews[i].setText(names[i]);
            tabViews[i].setTextColor(i == t ? C_BRAND : C_SUB);
            tabViews[i].setTypeface(i == t ? android.graphics.Typeface.DEFAULT_BOLD : android.graphics.Typeface.DEFAULT);
            GradientDrawable g = new GradientDrawable();
            g.setColor(i == t ? C_SOFT : 0x00000000);
            g.setCornerRadius(dp(8));
            tabViews[i].setBackground(g);
        }
        if (topAddView != null) {
            topAddView.setText(t == 0 ? "＋ 好友" : (t == 1 ? "＋ 群聊" : "＋ 节点"));
        }
        if (t == 0) {
            setQuickActions(new String[][]{{"扫一扫加好友", "add_friend"}, {"我的二维码", "my_card"}, {"邀请码", "invite"}});
        } else if (t == 1) {
            setQuickActions(new String[][]{{"扫一扫加群", "add_group"}, {"创建群聊", "new_group"}});
        } else {
            setQuickActions(new String[][]{{"加节点（EasyTier 中转）", "add_node"}, {"探测在线", "probe_nodes"}});
        }
        lastSig = "";
        refresh();
    }

    private void startPolling() {
        if (pollRunning) return;
        pollRunning = true;
        ui.postDelayed(new Runnable() {
            @Override public void run() {
                try { if (foreground && uiBuilt) refresh(); }
                catch (Throwable t) { blog("poll error " + android.util.Log.getStackTraceString(t)); }
                ui.postDelayed(this, 2500);
            }
        }, 300);
    }

    private void refresh() {
        // 好友、群列表并行拉取，谁先回来谁先刷新，降低首屏等待
        api("GET", "/api/friends", null, r -> {
            if (r != null && r.optBoolean("ok")) {
                JSONArray a = r.optJSONArray("friends");
                if (a != null) friends = a;
            }
            rebuildList();
        });
        api("GET", "/api/groups", null, r -> {
            if (r != null && r.optBoolean("ok")) {
                JSONArray a = r.optJSONArray("groups");
                if (a != null) groups = a;
            }
            rebuildList();
            if (!conv.isEmpty()) loadMessages();
        });
        if (tab == 2) loadNodes();
    }

    private void loadNodes() {
        api("GET", "/api/nodes", null, r -> {
            if (r != null && r.optBoolean("ok")) {
                JSONArray a = r.optJSONArray("nodes");
                if (a != null) nodes = a;
            }
            rebuildList();
        });
    }

    private void rebuildList() {
        List<String> titles = new ArrayList<>();
        List<String> keys = new ArrayList<>();
        List<Integer> kinds = new ArrayList<>();
        long now = System.currentTimeMillis() / 1000;
        if (tab == 0) {
            for (int i = 0; i < friends.length(); i++) {
                JSONObject f = friends.optJSONObject(i);
                if (f == null) continue;
                titles.add((f.optBoolean("online") ? "● " : "○ ") + jstr(f, "name") + (f.optBoolean("verified") ? " [已验]" : "") + "\n" + jstr(f, "addr"));
                keys.add(jstr(f, "peer_id"));
                kinds.add(1);
            }
        } else if (tab == 1) {
            for (int i = 0; i < groups.length(); i++) {
                JSONObject g = groups.optJSONObject(i);
                if (g == null) continue;
                titles.add(jstr(g, "name") + "  (" + g.optInt("members") + "人)");
                keys.add(jstr(g, "id"));
                kinds.add(2);
            }
        } else {
            for (int i = 0; i < nodes.length(); i++) {
                JSONObject n = nodes.optJSONObject(i);
                if (n == null) continue;
                String url = jstr(n, "url");
                boolean en = n.optBoolean("enabled", true);
                String st = probeState.get(url);
                String tail = "";
                if ("ok".equals(st)) {
                    Object rtt = probeRtt.get(url);
                    tail = "  · 在线" + (rtt == null ? "" : " " + rtt + "ms");
                } else if ("down".equals(st)) tail = "  · 离线";
                else if ("unknown".equals(st)) tail = "  · 非 TCP 未探测";
                String relay = n.optBoolean("relay", true) ? "可中转" : "仅直连";
                titles.add((en ? "✓ " : "✗ ") + jstr(n, "name") + "\n" + url + "  · " + relay + tail);
                keys.add(url);
                kinds.add(3);
            }
        }
        if (titles.isEmpty()) {
            titles.add(tab == 0 ? "还没有好友，点上方「＋ 好友」添加"
                : (tab == 1 ? "还没有群，点上方「＋ 加群」或「创建群聊」" : "还没有节点，点上方「＋ 加节点」添加"));
            keys.add("");
            kinds.add(0);
        }
        String sig = titles.toString();
        if (sig.equals(lastSig)) return;
        lastSig = sig;
        items.clear();
        items.addAll(titles);
        itemKeys.clear();
        itemKeys.addAll(keys);
        itemKinds.clear();
        itemKinds.addAll(kinds);
        adapter.notifyDataSetChanged();
    }

    private String nameOf(String pid) {
        if (pid.equals(myId)) return "我";
        for (int i = 0; i < friends.length(); i++) {
            JSONObject f = friends.optJSONObject(i);
            if (f != null && pid.equals(jstr(f, "peer_id"))) return jstr(f, "name");
        }
        return pid.length() > 8 ? pid.substring(0, 8) : pid;
    }

    private static String hhmm(long ts) {
        long t = ts + 8 * 3600;
        int d = (int) Math.floorMod(t, 86400L);
        return String.format("%02d:%02d", d / 3600, (d % 3600) / 60);
    }

    private void loadMessages() {
        if (conv.isEmpty()) return;
        String enc;
        try { enc = URLEncoder.encode(conv, "UTF-8"); } catch (Throwable t) { enc = conv; }
        final String wantConv = conv;
        api("GET", "/api/messages?conv=" + enc, null, r -> {
            if (!wantConv.equals(conv)) return; // 用户已经切走了
            if (r == null || !r.optBoolean("ok")) return;
            JSONArray arr = r.optJSONArray("messages");
            SpannableStringBuilder sb = new SpannableStringBuilder();
            int n = arr == null ? 0 : arr.length();
            for (int i = 0; i < n; i++) {
                JSONObject m = arr.optJSONObject(i);
                if (m == null) continue;
                sb.append(m.optBoolean("encrypted") ? "[ENC加密] " : "").append(nameOf(jstr(m, "sender"))).append("  ").append(hhmm(m.optLong("ts", 0))).append("\n");
                String kind = jstr(m, "kind");
                if ("file".equals(kind)) {
                    String nm = jstr(m, "name");
                    if (nm.isEmpty()) nm = jstr(m, "text");
                    String stored = jstr(m, "file");
                    String ext = nm.contains(".") ? nm.substring(nm.lastIndexOf('.') + 1).toLowerCase() : "";
                    String icon = (ext.matches("png|jpg|jpeg|gif|webp|bmp")) ? "[图片] " : (ext.matches("mp4|webm|mkv|mov")) ? "[视频] " : (ext.matches("mp3|wav|ogg|m4a|flac")) ? "[音频] " : "[文件] ";
                    String label = icon + nm + "  （点这里：打开 / 保存到本机 / 发送）\n\n";
                    int start = sb.length();
                    sb.append(label);
                    final String fStored = stored;
                    final String fName = nm;
                    sb.setSpan(new ClickableSpan() {
                        @Override public void onClick(View w) { fileActionDialog(fStored, fName); }
                        @Override public void updateDrawState(android.text.TextPaint ds) {
                            super.updateDrawState(ds); ds.setColor(C_BRAND); ds.setUnderlineText(true);
                        }
                    }, start, start + label.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                } else {
                    sb.append(jstr(m, "text")).append("\n\n");
                }
            }
            String out = sb.length() == 0 ? "还没有消息。说点什么吧。" : sb.toString();
            if (!out.equals(lastChat)) {
                lastChat = out;
                chatView.setText(sb);
                chatView.setMovementMethod(LinkMovementMethod.getInstance());
                scroll.post(() -> scroll.fullScroll(View.FOCUS_DOWN));
            }
        });
    }

    private String addrOf(String peerId) {
        for (int i = 0; i < friends.length(); i++) {
            JSONObject f = friends.optJSONObject(i);
            if (f != null && peerId.equals(jstr(f, "peer_id"))) return jstr(f, "addr");
        }
        return "";
    }

    private void doSend() {
        if (conv.isEmpty()) { toast("先在上面选一个会话"); return; }
        String text = input.getText().toString().trim();
        if (text.isEmpty()) return;
        JSONObject body = new JSONObject();
        String path;
        try {
            if (convKind == 2) {
                path = "/api/group/send";
                body.put("group", conv);
                body.put("text", text);
            } else {
                String addr = addrOf(conv);
                if (addr.isEmpty()) { toast("这个好友还没有地址，请让对方上线后重加或补地址"); return; }
                path = "/api/send";
                body.put("to", addr);
                body.put("conv", conv);
                body.put("text", text);
            }
        } catch (Throwable t) { return; }
        api("POST", path, body, r -> {
            if (r != null && r.optBoolean("ok")) {
                input.setText("");
                lastChat = "";
                loadMessages();
            } else {
                toast("发送失败：" + (r == null ? "连不上本机界面服务" : jstr(r, "error")));
            }
        });
    }

    // ------------------------------------------------------------------
    // 菜单与各种对话框
    // ------------------------------------------------------------------
    private void showMore() {
        String[] opts = {"联机与虚拟网（一起玩游戏/扫描开服/参数）", "扫一扫加好友", "加好友", "加群", "创建群聊", "群管理（改名/公告/模式/管理员）", "群成员（禁言/移出/转让群主）", "拉好友进群（勾选自己的好友）", "加节点", "探测节点在线", "我的二维码", "文件库（发送/保存到本机/打开）", "语音通话", "视频通话", "观看对方屏幕", "摄像头查看（全屏）", "通话/外部程序设置", "远控：生成邀请", "远控：连接与控制", "文件夹共享（我的共享/浏览对方文件夹）", "一次性邀请码", "安卓被控：开始共享本机屏幕", "安卓被控：停止共享", "修改昵称", "汇聚设置", "同步", "帮助", "刷新", "🔍 全局搜索聊天记录", "📅 日历日程", "🧩 小程序（WASM 沙箱）", "🌐 Matrix 联邦互通", "🧵 话题线程（查看 / 回复话题）", "⬇ 通话工具：检查 / 一键安装 FFmpeg"};
        new AlertDialog.Builder(this)
            .setTitle("FXQE 更多功能")
            .setItems(opts, (d, which) -> {
                switch (which) {
                    case 0: lanGameDialog(); break;
                    case 1: chooseScan("friend"); break;
                    case 2: addFriendDialog(); break;
                    case 3: addGroupDialog(); break;
                    case 4: createGroupDialog(); break;
                    case 5: groupManageDialog(); break;
                    case 6: groupMembersDialog(); break;
                    case 7: inviteFriendsDialog(); break;
                    case 8: addNodeDialog(); break;
                    case 9: probeNodes(); break;
                    case 10: myCardDialog(); break;
                    case 11: filesDialog(); break;
                    case 12: callMedia("audio"); break;
                    case 13: callMedia("video"); break;
                    case 14: callMedia("screen"); break;
                    case 15: callMedia("camera"); break;
                    case 16: callSettingsDialog(); break;
                    case 17: remoteInviteDialog(); break;
                    case 18: remoteControlDialog(); break;
                    case 19: folderShareDialog(); break;
                    case 20: inviteDialog(); break;
                    case 21: new FxqeAndroidBridge().startHostCapture(); break;
                    case 22: new FxqeAndroidBridge().stopHostCapture(); break;
                    case 23: nicknameDialog(); break;
                    case 24: rendezvousDialog(); break;
                    case 25: doSync(); break;
                    case 26: helpDialog(); break;
                    case 28: searchDialog(); break;
                    case 29: calendarDialog(); break;
                    case 30: miniappsDialog(); break;
                    case 31: matrixDialog(); break;
                    case 32: threadsDialog(); break;
                    case 33: ffmpegDialog(); break;
                    default: lastSig = ""; refresh(); break;
                }
            })
            .show();
    }

    // ------------------------------------------------------------------
    // 联机与虚拟网（一起玩游戏 / 扫描开服 / 虚拟网参数）
    // ------------------------------------------------------------------
    private void lanGameDialog() {
        String[] opts = {"🎮 一起玩游戏（选好友）", "🔎 扫描好友开服", "📡 登记我开服的端口", "⚙ 虚拟网参数（P2P/UDP/IPv6/协议/MTU）", "退出联机模式"};
        new AlertDialog.Builder(this)
            .setTitle("联机与虚拟网")
            .setMessage("加好友后点「一起玩游戏」，双方会自动进入同一个 EasyTier 虚拟局域网；默认不启用 UPnP、不转发任何公网端口。对方开服后点扫描即可看到地址。")
            .setPositiveButton("打开菜单", (d, w) -> new AlertDialog.Builder(this).setTitle("联机与虚拟网").setItems(opts, (dd, i) -> {
                if (i == 0) gamePickFriend();
                else if (i == 1) gameScan();
                else if (i == 2) gameRegisterDialog();
                else if (i == 3) gameParamsDialog();
                else api("POST", "/api/game/stop", new JSONObject(), r -> toast("已退出联机模式"));
            }).show())
            .setNegativeButton("关闭", null)
            .show();
    }

    private void gamePickFriend() {
        if (friends == null || friends.length() == 0) { toast("还没有好友，先加好友并等双方上线"); return; }
        final String[] labels = new String[friends.length()];
        final String[] ids = new String[friends.length()];
        for (int i = 0; i < friends.length(); i++) {
            JSONObject f = friends.optJSONObject(i);
            if (f == null) { labels[i] = "好友"; ids[i] = ""; continue; }
            ids[i] = jstr(f, "peer_id");
            labels[i] = jstr(f, "name") + " · " + (ids[i].length() > 6 ? ids[i].substring(0, 6) : ids[i]);
        }
        new AlertDialog.Builder(this).setTitle("和谁一起玩游戏？").setItems(labels, (d, i) -> {
            try {
                JSONObject b = new JSONObject(); b.put("peer", ids[i]);
                api("POST", "/api/game/start", b, r -> toast(r != null && r.optBoolean("ok") ? ("已进入联机模式：" + jstr(r, "note")) : ("启动失败：" + (r == null ? "连不上服务" : jstr(r, "error")))));
            } catch (Throwable t) {}
        }).setNegativeButton("取消", null).show();
    }

    private void gameScan() {
        toast("正在扫描好友开服…");
        api("POST", "/api/game/scan", new JSONObject(), r -> {
            if (r == null || !r.optBoolean("ok")) { toast("扫描失败：" + (r == null ? "连不上服务" : jstr(r, "error"))); return; }
            JSONArray list = r.optJSONArray("servers");
            StringBuilder sb = new StringBuilder();
            sb.append("扫描了 ").append(r.optInt("candidates", 0)).append(" 个虚拟网候选地址。\n");
            if (list == null || list.length() == 0) {
                sb.append("\n暂时没发现好友开服。\n请确认已和好友点过「一起玩游戏」，双方虚拟局域网开启（首次开启后重启 FXQE 生效），对方开服后再扫一次。");
            } else {
                for (int i = 0; i < list.length() && i < 15; i++) {
                    JSONObject g = list.optJSONObject(i);
                    if (g == null) continue;
                    String addr = jstr(g, "ip") + ":" + g.optInt("port", 0);
                    sb.append("\n· ").append(jstr(g, "game")).append("  ").append(addr).append("/").append(jstr(g, "proto"))
                      .append("  （").append(jstr(g, "peer_name")).append("，").append(jstr(g, "source")).append("）");
                }
                sb.append("\n\n把对应地址填进游戏「多人/直连」即可。");
            }
            String copyable = sb.toString();
            new AlertDialog.Builder(this).setTitle("好友开服").setMessage(copyable)
                .setPositiveButton("复制结果", (d, w) -> copyText(copyable, "已复制开服列表"))
                .setNegativeButton("关闭", null).show();
        });
    }

    private void gameRegisterDialog() {
        LinearLayout box = new LinearLayout(this); box.setOrientation(LinearLayout.VERTICAL); box.setPadding(dp(18), dp(8), dp(18), 0);
        EditText ePort = settingEdit(box, "端口（例如 25565）", ""); ePort.setInputType(InputType.TYPE_CLASS_NUMBER);
        EditText eGame = settingEdit(box, "游戏名（例如 Minecraft）", "");
        EditText eProto = settingEdit(box, "协议（tcp 或 udp，默认 tcp）", "tcp");
        new AlertDialog.Builder(this).setTitle("登记我开服").setView(box)
            .setPositiveButton("登记", (d, w) -> {
                try {
                    JSONObject b = new JSONObject();
                    b.put("port", Integer.parseInt(ePort.getText().toString().trim()));
                    String g = eGame.getText().toString().trim();
                    b.put("game", g.isEmpty() ? "自定义服务" : g);
                    b.put("proto", "udp".equalsIgnoreCase(eProto.getText().toString().trim()) ? "udp" : "tcp");
                    b.put("name", "");
                    api("POST", "/api/game/register", b, r -> toast(r != null && r.optBoolean("ok") ? "已登记，好友扫描即可看到" : "登记失败"));
                } catch (Throwable t) { toast("端口必须是数字"); }
            }).setNegativeButton("取消", null).show();
    }

    private void gameParamsDialog() {
        api("GET", "/api/lan", null, r -> {
            JSONObject p = r == null ? null : r.optJSONObject("params");
            final boolean ipv6 = p != null && p.optBoolean("ipv6", true);
            final boolean p2p = p == null || p.optBoolean("p2p", true);
            final boolean udp = p == null || p.optBoolean("udp_hole", true);
            final boolean tcp = p == null || p.optBoolean("tcp_hole", true);
            final boolean bc = p == null || p.optBoolean("udp_broadcast", true);
            final boolean upnp = p != null && p.optBoolean("upnp", false);
            final boolean lat = p != null && p.optBoolean("latency_first", false);
            final String proto = p == null ? "tcp" : p.optString("protocol", "tcp");
            final int mtu = p == null ? 1380 : p.optInt("mtu", 1380);
            LinearLayout box = new LinearLayout(this); box.setOrientation(LinearLayout.VERTICAL); box.setPadding(dp(18), dp(8), dp(18), 0);
            EditText e = settingEdit(box, "参数（空格分隔；布尔用 on/off）：p2p udp tcp ipv6 broadcast upnp latency protocol mtu", 
                "p2p=" + (p2p?"on":"off") + " udp=" + (udp?"on":"off") + " tcp=" + (tcp?"on":"off") + " ipv6=" + (ipv6?"on":"off")
                + " broadcast=" + (bc?"on":"off") + " upnp=" + (upnp?"on":"off") + " latency=" + (lat?"on":"off") + " protocol=" + proto + " mtu=" + mtu);
            new AlertDialog.Builder(this).setTitle("虚拟网参数").setView(box)
                .setPositiveButton("保存", (d, w) -> {
                    JSONObject b = new JSONObject();
                    for (String kv : e.getText().toString().trim().split("\\s+")) {
                        String[] kvp = kv.split("=", 2); if (kvp.length != 2) continue;
                        String k = kvp[0].trim(), v = kvp[1].trim();
                        boolean on = v.equalsIgnoreCase("on") || v.equals("1") || v.equalsIgnoreCase("true") || v.equals("开");
                        try {
                            if (k.equals("p2p")) b.put("p2p", on);
                            else if (k.equals("udp") || k.equals("udp_hole")) b.put("udp_hole", on);
                            else if (k.equals("tcp") || k.equals("tcp_hole")) b.put("tcp_hole", on);
                            else if (k.equals("ipv6")) b.put("ipv6", on);
                            else if (k.equals("upnp")) b.put("upnp", on);
                            else if (k.equals("broadcast") || k.equals("udp_broadcast")) b.put("udp_broadcast", on);
                            else if (k.equals("latency") || k.equals("latency_first")) b.put("latency_first", on);
                            else if (k.equals("p2p_only")) b.put("p2p_only", on);
                            else if (k.equals("protocol")) b.put("protocol", v.toLowerCase());
                            else if (k.equals("mtu")) b.put("mtu", Integer.parseInt(v));
                        } catch (Throwable ignored) {}
                    }
                    api("POST", "/api/lan/params", b, x -> toast(x != null && x.optBoolean("ok") ? ("已保存，重启 FXQE 生效：" + jstr(x, "note")) : "保存失败"));
                }).setNegativeButton("取消", null).show();
        });
    }

    /** 把 /api/qr 返回的 0/1 点阵画成真正可扫的二维码位图 */
    private static Bitmap qrBitmap(JSONArray rows, int size) {
        if (rows == null || size <= 0) return null;
        int quiet = 4;
        int total = size + quiet * 2;
        int scale = Math.max(2, 720 / total);
        int px = total * scale;
        int[] pixels = new int[px * px];
        for (int i = 0; i < pixels.length; i++) pixels[i] = 0xFFFFFFFF;
        for (int y = 0; y < rows.length() && y < size; y++) {
            String row = rows.optString(y, "");
            for (int x = 0; x < row.length() && x < size; x++) {
                if (row.charAt(x) == '1') {
                    int cx = (x + quiet) * scale, cy = (y + quiet) * scale;
                    for (int dy = 0; dy < scale; dy++) {
                        int off = (cy + dy) * px + cx;
                        for (int dx = 0; dx < scale; dx++) pixels[off + dx] = 0xFF000000;
                    }
                }
            }
        }
        return Bitmap.createBitmap(pixels, px, px, Bitmap.Config.ARGB_8888);
    }

    /** 弹出带真实二维码图片的对话框（白底，方便对方扫一扫） */
    private void showQrDialog(final String title, final String text, final String info, final String okCopyLabel) {
        if (text == null || text.isEmpty()) { toast("没有可显示的二维码内容"); return; }
        String enc;
        try { enc = URLEncoder.encode(text, "UTF-8"); } catch (Throwable t) { enc = text; }
        api("GET", "/api/qr?text=" + enc, null, r -> {
            if (r == null || !r.optBoolean("ok")) {
                toast("二维码生成失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                return;
            }
            int size = r.optInt("size", 0);
            Bitmap bm = qrBitmap(r.optJSONArray("rows"), size);
            if (bm == null) { toast("二维码生成失败"); return; }
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setGravity(Gravity.CENTER_HORIZONTAL);
            box.setPadding(dp(16), dp(12), dp(16), dp(4));
            ImageView iv = new ImageView(this);
            iv.setImageBitmap(bm);
            iv.setBackgroundColor(Color.WHITE);
            iv.setPadding(dp(8), dp(8), dp(8), dp(8));
            box.addView(iv, lp(dp(260), dp(260)));
            TextView tv = new TextView(this);
            tv.setText((info == null || info.isEmpty() ? "" : info + "\n\n") + text);
            tv.setTextColor(C_TEXT);
            tv.setTextSize(12);
            tv.setTextIsSelectable(true);
            tv.setPadding(0, dp(10), 0, 0);
            tv.setMaxLines(6);
            tv.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            box.addView(tv);
            new AlertDialog.Builder(this)
                .setTitle(title)
                .setView(box)
                .setPositiveButton(okCopyLabel == null ? "复制内容" : okCopyLabel, (d, w) -> copyText(text, "已复制二维码内容"))
                .setNegativeButton("关闭", null)
                .show();
        });
    }

    private void myCardDialog() {
        api("GET", "/api/me", null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("连不上本机界面服务"); return; }
            myId = jstr(r, "peer_id");
            myName = jstr(r, "name");
            myQr = jstr(r, "friend_qr");
            String fid = jstr(r, "fingerprint");
            String info = "昵称：" + myName + "\n网络 ID：" + myId + "\n公钥指纹：" + fid;
            showQrDialog("我的二维码", myQr, info, "复制二维码内容");
        });
    }

    private void groupQrDialog(String gid) {
        for (int i = 0; i < groups.length(); i++) {
            JSONObject g = groups.optJSONObject(i);
            if (g != null && gid.equals(jstr(g, "id"))) {
                showQrDialog("群二维码 · " + jstr(g, "name"), jstr(g, "qr"),
                    "群 ID：" + gid + "\n让对方在 FXQE 里「扫一扫加群」扫这个码", "复制群二维码内容");
                return;
            }
        }
        toast("没找到这个群的二维码");
    }

    // ---- 扫一扫 / 从相册识别 ----
    private void chooseScan(final String action) {
        pendingScanAction = action;
        String[] opts = {"📷 相机扫一扫", "🖼 从相册图片识别"};
        new AlertDialog.Builder(this)
            .setTitle("扫二维码")
            .setItems(opts, (d, which) -> {
                if (which == 0) {
                    try {
                        startActivityForResult(new Intent(this, ScannerActivity.class), REQ_SCAN);
                    } catch (Throwable t) {
                        toast("打不开相机：" + t.getMessage());
                    }
                } else {
                    try {
                        Intent it = new Intent(Intent.ACTION_GET_CONTENT);
                        it.setType("image/*");
                        it.addCategory(Intent.CATEGORY_OPENABLE);
                        startActivityForResult(Intent.createChooser(it, "选择二维码图片"), REQ_GALLERY);
                    } catch (Throwable t) {
                        toast("打不开相册：" + t.getMessage());
                    }
                }
            }).show();
    }

    private String groupNameById(String gid) {
        for (int i = 0; i < groups.length(); i++) {
            JSONObject g = groups.optJSONObject(i);
            if (g != null && gid.equals(jstr(g, "id"))) return jstr(g, "name");
        }
        return "";
    }

    private void groupManageDialog() {
        if (conv.isEmpty() || convKind != 2) { toast("先在群里选一个群聊"); return; }
        api("GET", "/api/groups/members?group=" + enc(conv), null, mr -> {
            JSONArray mems = mr != null && mr.optBoolean("ok") ? mr.optJSONArray("members") : new JSONArray();
            JSONObject g = null;
            for (int i = 0; i < groups.length(); i++) { JSONObject x = groups.optJSONObject(i); if (x != null && conv.equals(jstr(x, "id"))) { g = x; break; } }
            if (g == null) { toast("读不到群信息"); return; }
            final JSONObject fg = g;
            final JSONArray fmems = mems;
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setPadding(dp(18), dp(10), dp(18), dp(4));
            EditText en = settingEdit(box, "群名称", jstr(fg, "name"));
            EditText eno = settingEdit(box, "群公告", jstr(fg, "notice"));
            EditText em = settingEdit(box, "权限模式（A=仅群主 / B=管理员可协助）", jstr(fg, "mode"));
            EditText ew = settingEdit(box, "敏感词（逗号分隔，仅群主可改）", "");
            EditText ea = settingEdit(box, "管理员（填成员 peer_id，逗号分隔；仅群主可改）", "");
            new AlertDialog.Builder(this).setTitle("群管理").setView(new ScrollView(this) {{ addView(box); }})
                .setPositiveButton("保存", (d, w) -> {
                    JSONObject b = new JSONObject();
                    try {
                        String nm = en.getText().toString().trim();
                        String nt = eno.getText().toString().trim();
                        String md = em.getText().toString().trim().toUpperCase().startsWith("B") ? "B" : "A";
                        b.put("group", conv);
                        b.put("name", nm);
                        b.put("notice", nt);
                        b.put("mode", md);
                        String ws = ew.getText().toString().trim();
                        if (!ws.isEmpty()) {
                            JSONArray wa = new JSONArray();
                            for (String x : ws.split("[,，]")) if (!x.trim().isEmpty()) wa.put(x.trim());
                            b.put("sensitive_words", wa);
                        }
                        String as = ea.getText().toString().trim();
                        JSONArray aa = new JSONArray();
                        for (String x : as.split("[,，]")) {
                            String k = x.trim(); if (k.isEmpty()) continue;
                            for (int i = 0; i < fmems.length(); i++) {
                                JSONObject m = fmems.optJSONObject(i);
                                if (m != null && (k.equals(jstr(m, "peer_id")) || jstr(m, "peer_id").startsWith(k))) { aa.put(jstr(m, "peer_id")); break; }
                            }
                        }
                        if (aa.length() > 0 || as.isEmpty()) {
                            // 空字符串不提交 admins，避免非群主误删管理员；只有显式输入才更新
                            if (!as.isEmpty() || fg.optBoolean("owner")) b.put("admins", aa);
                        }
                    } catch (Throwable t) {}
                    api("POST", "/api/groups/update", b, r -> {
                        if (r != null && r.optBoolean("ok")) { toast("群设置已保存"); lastSig = ""; refresh(); }
                        else toast("保存失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                    });
                }).setNegativeButton("取消", null).show();
        });
    }

    /** 拉自己的好友进群：只列出尚未在群里的好友，多选勾选后提交 /api/groups/add_members */
    private void inviteFriendsDialog() {
        if (conv.isEmpty() || convKind != 2) { toast("先在群里选一个群聊"); return; }
        final String gid = conv;
        JSONObject meG = null;
        for (int i = 0; i < (groups == null ? 0 : groups.length()); i++) {
            JSONObject g = groups.optJSONObject(i);
            if (g != null && gid.equals(jstr(g, "id"))) { meG = g; break; }
        }
        if (meG != null && !meG.optBoolean("owner")) { toast("只有群主能直接把好友拉进群"); return; }
        api("GET", "/api/groups/members?group=" + enc(gid), null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取群成员失败"); return; }
            JSONArray ms = r.optJSONArray("members");
            java.util.HashSet<String> inGroup = new java.util.HashSet<>();
            if (ms != null) for (int i = 0; i < ms.length(); i++) {
                JSONObject m = ms.optJSONObject(i);
                if (m != null) inGroup.add(jstr(m, "peer_id"));
            }
            java.util.ArrayList<JSONObject> cands = new java.util.ArrayList<>();
            for (int i = 0; i < (friends == null ? 0 : friends.length()); i++) {
                JSONObject f = friends.optJSONObject(i);
                if (f != null && !inGroup.contains(jstr(f, "peer_id"))) cands.add(f);
            }
            if (cands.isEmpty()) { toast("没有可拉进群的好友（好友都已在群里，或还没加好友）"); return; }
            final String[] labels = new String[cands.size()];
            final boolean[] checked = new boolean[cands.size()];
            for (int i = 0; i < cands.size(); i++) {
                JSONObject f = cands.get(i);
                String pid = jstr(f, "peer_id");
                labels[i] = jstr(f, "name") + "  " + pid.substring(0, Math.min(8, pid.length())) + (f.optBoolean("online") ? "  在线" : "  离线");
            }
            new AlertDialog.Builder(this).setTitle("勾选要拉进群的好友")
                .setMultiChoiceItems(labels, checked, (d, which, isChecked) -> checked[which] = isChecked)
                .setPositiveButton("拉进群聊", (d, w) -> {
                    JSONArray peers = new JSONArray();
                    for (int i = 0; i < cands.size(); i++) if (checked[i]) peers.put(jstr(cands.get(i), "peer_id"));
                    if (peers.length() == 0) { toast("先勾选至少一位好友"); return; }
                    try {
                        JSONObject b = new JSONObject();
                        b.put("group", gid);
                        b.put("peers", peers);
                        toast("正在拉进群并分发群密钥…");
                        api("POST", "/api/groups/add_members", b, x -> {
                            if (x != null && x.optBoolean("ok")) {
                                JSONArray added = x.optJSONArray("added");
                                int na = added == null ? 0 : added.length();
                                int notified = x.optInt("notified", 0);
                                int total = x.optInt("members", 0);
                                StringBuilder sb = new StringBuilder("已加入 " + na + " 人，已通知 " + notified + " 人，当前成员 " + total + " 人");
                                JSONArray res = x.optJSONArray("results");
                                if (res != null) for (int i = 0; i < res.length(); i++) {
                                    JSONObject one = res.optJSONObject(i);
                                    if (one != null && !one.optBoolean("ok")) sb.append("\n未成功：").append(jstr(one, "name")).append("：").append(jstr(one, "error"));
                                }
                                new AlertDialog.Builder(this).setTitle("拉好友进群").setMessage(sb.toString()).setPositiveButton("好", null).show();
                                lastSig = ""; refresh();
                            } else toast("拉进群失败：" + (x == null ? "连不上服务" : jstr(x, "error")));
                        });
                    } catch (Throwable t) { toast("提交失败：" + t.getMessage()); }
                })
                .setNegativeButton("取消", null).show();
        });
    }

    private void groupMembersDialog() {
        if (conv.isEmpty() || convKind != 2) { toast("先在群里选一个群聊"); return; }
        api("GET", "/api/groups/members?group=" + enc(conv), null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取成员失败"); return; }
            JSONArray ms = r.optJSONArray("members");
            int n = ms == null ? 0 : ms.length();
            String[] labels = new String[n];
            final JSONArray fm = ms == null ? new JSONArray() : ms;
            for (int i = 0; i < n; i++) {
                JSONObject m = fm.optJSONObject(i);
                labels[i] = (m == null ? "?" : jstr(m, "name")) + " [" + (m == null ? "" : jstr(m, "role")) + "] " + (m == null ? "" : jstr(m, "peer_id").substring(0, Math.min(8, jstr(m, "peer_id").length())));
            }
            new AlertDialog.Builder(this).setTitle("群成员（点成员操作）").setItems(labels, (d, w) -> {
                JSONObject m = fm.optJSONObject(w);
                if (m == null) return;
                final String pid = jstr(m, "peer_id");
                final boolean muted = m.optBoolean("muted");
                String[] acts = {"禁言/解除禁言", "移出群聊", "转让群主"};
                new AlertDialog.Builder(this).setTitle(jstr(m, "name")).setItems(acts, (d2, a) -> {
                    JSONObject b = new JSONObject();
                    String path;
                    try {
                        if (a == 0) { path = "/api/groups/mute"; b.put("group", conv); b.put("peer", pid); b.put("muted", !muted); b.put("minutes", 0); }
                        else if (a == 1) { path = "/api/groups/kick"; b.put("group", conv); b.put("peer", pid); }
                        else { path = "/api/groups/transfer"; b.put("group", conv); b.put("peer", pid); }
                    } catch (Throwable t) { return; }
                    api("POST", path, b, x -> {
                        if (x != null && x.optBoolean("ok")) { toast("操作成功"); lastSig = ""; refresh(); }
                        else toast("失败：" + (x == null ? "连不上服务" : jstr(x, "error")));
                    });
                }).show();
            }).show();
        });
    }

    private void filesDialog() {
        api("GET", "/api/files", null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取文件库失败"); return; }
            JSONArray fs = r.optJSONArray("files");
            int n = fs == null ? 0 : fs.length();
            if (n == 0) { toast("还没有收发过文件"); return; }
            final JSONArray ff = fs;
            String[] labels = new String[n];
            for (int i = 0; i < n; i++) {
                JSONObject f = ff.optJSONObject(i);
                if (f == null) continue;
                labels[i] = jstr(f, "name") + "  (" + (f.optLong("size", 0) / 1024) + " KB)";
            }
            new AlertDialog.Builder(this).setTitle("文件库（共享文件）").setItems(labels, (d, w) -> {
                JSONObject f = ff.optJSONObject(w);
                if (f == null) return;
                final String stored = jstr(f, "stored");
                String[] acts = {"发送到当前会话", "用外部应用打开", "保存到本机（选择保存位置）"};
                new AlertDialog.Builder(this).setTitle(jstr(f, "name")).setItems(acts, (d2, a) -> {
                    if (a == 2) { saveFileToLocal(stored, jstr(f, "name")); return; }
                    if (a == 1) { openLocalFile(stored); return; }
                    if (conv.isEmpty()) { toast("先选择要发送的好友或群"); return; }
                    JSONObject b = new JSONObject();
                    try { b.put("conv", conv); b.put("stored", stored); } catch (Throwable t) { return; }
                    api("POST", "/api/file/send", b, x -> {
                        if (x != null && x.optBoolean("ok")) {
                            if (x.optBoolean("group")) toast("已分发给 " + x.optInt("ok_count", 0) + " 位在线群成员");
                            else toast("已发送");
                            lastChat = ""; loadMessages();
                        } else toast("发送失败：" + (x == null ? "连不上服务" : jstr(x, "error")));
                    });
                }).show();
            }).show();
        });
    }

    private void fileActionDialog(final String stored, final String name) {
        String[] acts = {"用外部应用打开", "保存到本机（选择保存位置）", "发送到当前会话"};
        new AlertDialog.Builder(this).setTitle(name == null || name.isEmpty() ? stored : name).setItems(acts, (d, a) -> {
            if (a == 0) openLocalFile(stored);
            else if (a == 1) saveFileToLocal(stored, name);
            else {
                if (conv.isEmpty()) { toast("先选择要发送的好友或群"); return; }
                JSONObject b = new JSONObject();
                try { b.put("conv", conv); b.put("stored", stored); } catch (Throwable t) { return; }
                api("POST", "/api/file/send", b, x -> {
                    if (x != null && x.optBoolean("ok")) { toast("已发送"); lastChat = ""; loadMessages(); }
                    else toast("发送失败：" + (x == null ? "连不上服务" : jstr(x, "error")));
                });
            }
        }).show();
    }

    private String pendingSaveStored = "", pendingSaveName = "";

    private void saveFileToLocal(final String stored, final String name) {
        if (stored == null || stored.isEmpty()) { toast("没有本地文件"); return; }
        File f = new File(new File(dataDir(), "files"), stored);
        if (!f.isFile()) { toast("本地文件不存在（可能还在传输或已被清理）"); return; }
        pendingSaveStored = stored;
        pendingSaveName = (name == null || name.isEmpty()) ? stored : name;
        try {
            Intent it = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            it.addCategory(Intent.CATEGORY_OPENABLE);
            it.setType("application/octet-stream");
            it.putExtra(Intent.EXTRA_TITLE, pendingSaveName);
            startActivityForResult(it, REQ_SAVE_FILE);
        } catch (Throwable t) { toast("打不开系统保存对话框：" + t.getMessage()); }
    }

    // ===== 3.3.1 文件夹共享（安卓端） =====
    private String shareConv = "", shareId = "", shareName = "", shareMode = "ro", sharePath = "", shareUploadName = "";
    private android.app.AlertDialog shareBrowseDlg;

    private void folderShareDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(16), dp(10), dp(16), dp(4));
        TextView btnNew = textBtn("＋ 共享我的一个文件夹（可读写/只读）", Color.WHITE, C_BRAND);
        btnNew.setOnClickListener(v -> shareCreateDialog());
        box.addView(btnNew, lp(-1, -2));
        TextView btnMine = textBtn("我的共享列表 / 取消共享", C_TEXT, C_SOFT);
        btnMine.setOnClickListener(v -> mySharesDialog());
        box.addView(btnMine, lp(-1, -2));
        if (!conv.isEmpty() && convKind != 2) {
            TextView btnRemote = textBtn("浏览当前好友共享给我的文件夹", C_TEXT, C_SOFT);
            btnRemote.setOnClickListener(v -> remoteSharesDialog());
            box.addView(btnRemote, lp(-1, -2));
        } else {
            TextView tip = new TextView(this);
            tip.setText("先在主界面选一位好友，再回来可远程浏览/修改对方共享的文件夹。");
            tip.setTextColor(C_SUB); tip.setTextSize(13);
            box.addView(tip);
        }
        new AlertDialog.Builder(this).setTitle("文件夹共享（远程操作对方文件夹）")
            .setView(new ScrollView(this) {{ addView(box); }})
            .setPositiveButton("关闭", null).show();
    }

    private void shareCreateDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(16), dp(10), dp(16), dp(4));
        final EditText enPath = settingEdit(box, "本机文件夹绝对路径", "/sdcard/Download");
        final EditText enName = settingEdit(box, "共享名称（可留空）", "");
        final EditText enMode = settingEdit(box, "权限：rw=可读写，ro=只读", "rw");
        final EditText enAllowed = settingEdit(box, "允许的好友 ID（留空=所有好友，逗号分隔）", "");
        new AlertDialog.Builder(this).setTitle("共享我的文件夹").setView(new ScrollView(this) {{ addView(box); }})
            .setPositiveButton("开始共享", (d, w) -> {
                JSONObject b = new JSONObject();
                try {
                    b.put("path", enPath.getText().toString().trim());
                    b.put("name", enName.getText().toString().trim());
                    b.put("mode", "ro".equalsIgnoreCase(enMode.getText().toString().trim()) ? "ro" : "rw");
                    b.put("allowed", enAllowed.getText().toString().trim());
                } catch (Throwable t) { return; }
                api("POST", "/api/shares", b, r -> {
                    if (r != null && r.optBoolean("ok")) toast("已共享：" + jstr(r, "name") + "（" + ("rw".equals(jstr(r, "mode")) ? "可读写" : "只读") + "）");
                    else toast("共享失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                });
            })
            .setNegativeButton("取消", null).show();
    }

    private void mySharesDialog() {
        api("GET", "/api/shares", null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取共享列表失败"); return; }
            final JSONArray arr = r.optJSONArray("shares");
            int n = arr == null ? 0 : arr.length();
            if (n == 0) { toast("还没有共享文件夹"); return; }
            String[] labels = new String[n];
            for (int i = 0; i < n; i++) {
                JSONObject x = arr.optJSONObject(i);
                if (x != null) labels[i] = jstr(x, "name") + "  [" + jstr(x, "mode") + "]  " + jstr(x, "id");
            }
            new AlertDialog.Builder(this).setTitle("我的共享文件夹").setItems(labels, (d, w) -> {
                JSONObject x = arr.optJSONObject(w);
                if (x == null) return;
                final String id = jstr(x, "id");
                new AlertDialog.Builder(this).setTitle(jstr(x, "name"))
                    .setMessage("路径：" + jstr(x, "path") + "\n权限：" + ("rw".equals(jstr(x, "mode")) ? "可读写" : "只读") + "\n共享 ID：" + id)
                    .setPositiveButton("复制共享 ID", (d2, w2) -> copyText(id, "已复制共享 ID"))
                    .setNeutralButton("取消共享", (d2, w2) -> {
                        JSONObject b = new JSONObject(); try { b.put("id", id); } catch (Throwable t) {}
                        api("POST", "/api/shares/delete", b, rr -> toast(rr != null && rr.optBoolean("ok") ? "已取消共享" : "取消失败"));
                    }).setNegativeButton("关闭", null).show();
            }).show();
        });
    }

    private void remoteSharesDialog() {
        shareConv = conv;
        api("GET", "/api/shares/remote?conv=" + enc(conv), null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取好友共享失败：" + (r == null ? "连不上服务" : jstr(r, "error"))); return; }
            final JSONArray arr = r.optJSONArray("shares");
            int n = arr == null ? 0 : arr.length();
            if (n == 0) { toast("对方没有共享文件夹给你，或你不在允许名单里"); return; }
            String[] labels = new String[n];
            for (int i = 0; i < n; i++) {
                JSONObject x = arr.optJSONObject(i);
                if (x != null) labels[i] = jstr(x, "name") + "  [" + ("rw".equals(jstr(x, "mode")) ? "可读写" : "只读") + "]  " + jstr(x, "root_name");
            }
            new AlertDialog.Builder(this).setTitle("好友共享的文件夹").setItems(labels, (d, w) -> {
                JSONObject x = arr.optJSONObject(w);
                if (x == null) return;
                shareId = jstr(x, "id"); shareName = jstr(x, "name"); shareMode = jstr(x, "mode"); sharePath = "";
                showShareBrowser();
            }).show();
        });
    }

    private void showShareBrowser() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(12), dp(8), dp(12), dp(4));
        final TextView pathView = new TextView(this);
        pathView.setTextColor(C_SUB); pathView.setTextSize(12);
        box.addView(pathView);
        LinearLayout bar = new LinearLayout(this); bar.setOrientation(LinearLayout.HORIZONTAL);
        TextView up = textBtn("↑ 上一级", C_TEXT, C_SOFT);
        up.setOnClickListener(v -> { String[] a = sharePath.split("/"); StringBuilder b = new StringBuilder(); for (int i = 0; i + 1 < a.length; i++) { if (a[i].isEmpty()) continue; if (b.length() > 0) b.append('/'); b.append(a[i]); } sharePath = b.toString(); showShareBrowser(); });
        bar.addView(up);
        if ("rw".equals(shareMode)) {
            TextView mk = textBtn("＋ 新建文件夹", C_TEXT, C_SOFT);
            mk.setOnClickListener(v -> {
                final EditText en = new EditText(this); en.setHint("新文件夹名称");
                new AlertDialog.Builder(this).setTitle("新建文件夹").setView(en).setPositiveButton("创建", (dd, ww) -> {
                    String nm = en.getText().toString().trim(); if (nm.isEmpty()) return;
                    String p = sharePath.isEmpty() ? nm : sharePath + "/" + nm;
                    JSONObject b = new JSONObject(); try { b.put("conv", shareConv); b.put("share", shareId); b.put("path", p); } catch (Throwable t) {}
                    api("POST", "/api/share/mkdir", b, rr -> { toast(rr != null && rr.optBoolean("ok") ? "已新建文件夹" : "新建失败：" + (rr == null ? "连不上服务" : jstr(rr, "error"))); if (rr != null && rr.optBoolean("ok")) showShareBrowser(); });
                }).setNegativeButton("取消", null).show();
            });
            bar.addView(mk);
            TextView upfile = textBtn("⬆ 上传文件", C_TEXT, C_SOFT);
            upfile.setOnClickListener(v -> {
                try {
                    Intent it = new Intent(Intent.ACTION_GET_CONTENT); it.setType("*/*"); it.addCategory(Intent.CATEGORY_OPENABLE);
                    startActivityForResult(Intent.createChooser(it, "选择要上传到对方文件夹的文件"), REQ_SHARE_UPLOAD);
                } catch (Throwable t) { toast("打不开文件选择器：" + t.getMessage()); }
            });
            bar.addView(upfile);
        }
        box.addView(bar);
        final LinearLayout listBox = new LinearLayout(this);
        listBox.setOrientation(LinearLayout.VERTICAL);
        ScrollView sv = new ScrollView(this) {{ addView(listBox); }};
        box.addView(sv, new LinearLayout.LayoutParams(-1, dp(320)));
        String q = "/api/share/list?conv=" + enc(shareConv) + "&share=" + enc(shareId) + "&path=" + enc(sharePath);
        api("GET", q, null, r -> {
            pathView.setText("共享：" + shareName + "（" + ("rw".equals(shareMode) ? "可读写" : "只读") + "）  当前目录：/" + sharePath);
            listBox.removeAllViews();
            if (r == null || !r.optBoolean("ok")) {
                TextView t = new TextView(this); t.setText("读取失败：" + (r == null ? "连不上服务" : jstr(r, "error"))); t.setTextColor(C_SUB);
                listBox.addView(t); return;
            }
            JSONArray ents = r.optJSONArray("entries");
            int n = ents == null ? 0 : ents.length();
            if (n == 0) { TextView t = new TextView(this); t.setText("空文件夹"); t.setTextColor(C_SUB); listBox.addView(t); }
            for (int i = 0; i < n; i++) {
                final JSONObject x = ents.optJSONObject(i);
                if (x == null) continue;
                final String nm = jstr(x, "name");
                final boolean isDir = x.optBoolean("dir", false);
                final String full = sharePath.isEmpty() ? nm : sharePath + "/" + nm;
                LinearLayout row = new LinearLayout(this); row.setOrientation(LinearLayout.HORIZONTAL); row.setGravity(Gravity.CENTER_VERTICAL);
                TextView label = new TextView(this);
                label.setText((isDir ? "📁 " : "📄 ") + nm + (isDir ? "" : "  (" + (x.optLong("size", 0) / 1024) + " KB)"));
                label.setTextColor(C_TEXT); label.setTextSize(14); label.setPadding(dp(4), dp(9), dp(4), dp(9));
                label.setLayoutParams(new LinearLayout.LayoutParams(0, -2, 1f));
                label.setOnClickListener(v -> { if (isDir) { sharePath = full; showShareBrowser(); } else shareFileAction(full, nm); });
                row.addView(label);
                if ("rw".equals(shareMode)) {
                    TextView rn = textBtn("改名", C_SUB, 0);
                    rn.setOnClickListener(v -> {
                        final EditText en = new EditText(this); en.setText(nm);
                        new AlertDialog.Builder(this).setTitle("重命名").setView(en).setPositiveButton("确定", (dd, ww) -> {
                            String nn = en.getText().toString().trim(); if (nn.isEmpty()) return;
                            String par = full.contains("/") ? full.substring(0, full.lastIndexOf('/')) : "";
                            String to = par.isEmpty() ? nn : par + "/" + nn;
                            JSONObject b = new JSONObject(); try { b.put("conv", shareConv); b.put("share", shareId); b.put("path", full); b.put("to", to); } catch (Throwable t) {}
                            api("POST", "/api/share/rename", b, rr -> { toast(rr != null && rr.optBoolean("ok") ? "已改名" : "改名失败：" + (rr == null ? "连不上服务" : jstr(rr, "error"))); if (rr != null && rr.optBoolean("ok")) showShareBrowser(); });
                        }).setNegativeButton("取消", null).show();
                    });
                    row.addView(rn);
                    TextView del = textBtn("删除", C_SUB, 0);
                    del.setOnClickListener(v -> new AlertDialog.Builder(this).setTitle("删除远程文件/文件夹").setMessage("确定删除 /" + full + " ？")
                        .setPositiveButton("删除", (dd, ww) -> {
                            JSONObject b = new JSONObject(); try { b.put("conv", shareConv); b.put("share", shareId); b.put("path", full); } catch (Throwable t) {}
                            api("POST", "/api/share/delete", b, rr -> { toast(rr != null && rr.optBoolean("ok") ? "已删除" : "删除失败：" + (rr == null ? "连不上服务" : jstr(rr, "error"))); if (rr != null && rr.optBoolean("ok")) showShareBrowser(); });
                        }).setNegativeButton("取消", null).show());
                    row.addView(del);
                }
                listBox.addView(row);
            }
        });
        if (shareBrowseDlg != null) { try { shareBrowseDlg.dismiss(); } catch (Throwable t) {} }
        shareBrowseDlg = new AlertDialog.Builder(this).setTitle("远程文件夹").setView(new ScrollView(this) {{ addView(box); }})
            .setNegativeButton("关闭", null).create();
        shareBrowseDlg.show();
    }

    private void shareFileAction(final String remotePath, final String name) {
        String[] acts = {"下载到本机（保存到文件库并另存）", "下载到本机文件库"};
        new AlertDialog.Builder(this).setTitle("远程文件：" + name).setItems(acts, (d, a) -> {
            String q = "/api/share/download?conv=" + enc(shareConv) + "&share=" + enc(shareId) + "&path=" + enc(remotePath);
            api("GET", q, null, r -> {
                if (r != null && r.optBoolean("ok")) {
                    final String local = jstr(r, "local"); final String orig = jstr(r, "name");
                    toast("已下载到本机文件库：" + orig);
                    if (a == 0) saveFileToLocal(local, orig);
                } else toast("下载失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            });
        }).show();
    }

    private void rawPost(final String path, final byte[] data, final Cb cb) {
        new Thread(() -> {
            JSONObject res = null; HttpURLConnection c = null;
            try {
                URL u = new URL("http://127.0.0.1:" + uiPort + path);
                c = (HttpURLConnection) u.openConnection();
                c.setConnectTimeout(4000); c.setReadTimeout(180000); c.setRequestMethod("POST"); c.setUseCaches(false);
                String tk = apiToken();
                if (!tk.isEmpty()) c.setRequestProperty("X-FXQE-Token", tk);
                c.setRequestProperty("X-FXQE-Confirm", "1");
                c.setDoOutput(true); c.setRequestProperty("Content-Type", "application/octet-stream");
                c.setFixedLengthStreamingMode(data.length);
                c.connect();
                OutputStream os = c.getOutputStream(); os.write(data); os.close();
                InputStream is = c.getInputStream(); ByteArrayOutputStream bo = new ByteArrayOutputStream();
                byte[] buf = new byte[8192]; int n; while ((n = is.read(buf)) > 0) bo.write(buf, 0, n); is.close();
                res = new JSONObject(new String(bo.toByteArray(), "UTF-8"));
            } catch (Throwable t) { res = null; } finally { if (c != null) c.disconnect(); }
            final JSONObject r = res; ui.post(() -> cb.on(r));
        }, "fxqe-raw").start();
    }

    private String rcSession = "";

    private void remoteInviteDialog() {
        String[] opts = {"仅观看（view）", "可控制（control）", "一次性临时控制（temp）"};
        new AlertDialog.Builder(this).setTitle("远控：生成邀请").setItems(opts, (d, w) -> {
            String perm = w == 0 ? "view" : (w == 2 ? "temp" : "control");
            JSONObject b = new JSONObject();
            try { b.put("perm", perm); b.put("ttl", 600); } catch (Throwable t) {}
            api("POST", "/api/remote/invite", b, r -> {
                if (r != null && r.optBoolean("ok")) {
                    String js = r.optJSONObject("invite") == null ? "" : r.optJSONObject("invite").toString();
                    new AlertDialog.Builder(this).setTitle("远控邀请（600 秒有效）")
                        .setMessage("把下面整段 JSON 发给对方，对方在「远控：连接与控制」里粘贴建立会话：\n\n" + js)
                        .setPositiveButton("复制", (d2, w2) -> copyText(js, "已复制远控邀请 JSON"))
                        .setNegativeButton("关闭", null).show();
                } else toast("生成失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            });
        }).show();
    }

    private void remoteControlDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(16), dp(10), dp(16), dp(4));
        TextView tip = new TextView(this);
        tip.setText("远控：把对方的邀请 JSON 粘贴到下面，点「建立会话」，再用触控区/按钮发送鼠标键盘。当前会话：" + (rcSession.isEmpty() ? "未选择" : rcSession));
        tip.setTextColor(C_SUB); tip.setTextSize(13);
        box.addView(tip);
        EditText invEd = new EditText(this);
        invEd.setHint("粘贴对方发来的远控邀请 JSON");
        invEd.setTextColor(C_TEXT); invEd.setTextSize(12);
        box.addView(invEd);
        TextView conn = textBtn("用邀请建立远控会话", Color.WHITE, C_BRAND);
        conn.setOnClickListener(v -> {
            if (conv.isEmpty() || convKind == 2) { toast("先选一位好友作为被控端"); return; }
            String inv = invEd.getText().toString().trim();
            if (inv.isEmpty()) { toast("先粘贴邀请 JSON"); return; }
            JSONObject b = new JSONObject();
            try { b.put("conv", conv); b.put("invite", new JSONObject(inv)); } catch (Throwable t) { toast("邀请 JSON 格式不对"); return; }
            api("POST", "/api/remote/request", b, r -> {
                if (r != null && r.optBoolean("ok")) {
                    rcSession = jstr(r, "session_id");
                    toast("远控会话已建立：" + rcSession + "（" + jstr(r, "permission") + "）");
                } else toast("建立失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            });
        });
        box.addView(conn);
        TextView pad = new TextView(this);
        pad.setText("触控区：点一下＝移动鼠标并左键单击（按比例映射到被控端屏幕）");
        pad.setTextColor(C_TEXT); pad.setTextSize(13); pad.setPadding(0, dp(10), 0, dp(6));
        box.addView(pad);
        View touch = new View(this);
        touch.setBackgroundColor(C_SOFT);
        touch.setOnTouchListener((v, ev) -> {
            if (ev.getAction() == android.view.MotionEvent.ACTION_UP) {
                float x = ev.getX() / Math.max(1f, v.getWidth());
                float y = ev.getY() / Math.max(1f, v.getHeight());
                rcSend("click", (double) x, (double) y, "left", 1, "", "");
            }
            return true;
        });
        box.addView(touch, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(160)));
        LinearLayout btnRow = new LinearLayout(this);
        btnRow.setOrientation(LinearLayout.HORIZONTAL);
        String[] names = {"左键", "右键", "滚轮上", "滚轮下"};
        for (int i = 0; i < names.length; i++) {
            final int k = i;
            TextView b = textBtn(names[i], C_TEXT, C_SOFT);
            b.setPadding(dp(6), dp(8), dp(6), dp(8));
            b.setOnClickListener(v -> {
                rcLast[0] = Math.max(0, Math.min(1, rcLast[0]));
                rcLast[1] = Math.max(0, Math.min(1, rcLast[1]));
                if (k == 0) rcSend("click", rcLast[0], rcLast[1], "left", 1, "", "");
                else if (k == 1) rcSend("click", rcLast[0], rcLast[1], "right", 1, "", "");
                else if (k == 2) rcSend("scroll", rcLast[0], rcLast[1], "left", 3, "", "");
                else rcSend("scroll", rcLast[0], rcLast[1], "left", -3, "", "");
            });
            LinearLayout.LayoutParams lp2 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            btnRow.addView(b, lp2);
        }
        box.addView(btnRow);
        LinearLayout keyRow = new LinearLayout(this);
        keyRow.setOrientation(LinearLayout.HORIZONTAL);
        String[] keys = {"Enter", "退格", "Esc", "Tab"};
        for (int i = 0; i < keys.length; i++) {
            final String kk = keys[i].equals("退格") ? "Backspace" : (keys[i].equals("Esc") ? "Escape" : keys[i]);
            TextView b = textBtn(keys[i], C_TEXT, C_SOFT);
            b.setPadding(dp(6), dp(8), dp(6), dp(8));
            b.setOnClickListener(v -> rcSend("key", rcLast[0], rcLast[1], "left", 1, kk, ""));
            keyRow.addView(b, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        }
        box.addView(keyRow);
        LinearLayout txtRow = new LinearLayout(this);
        EditText txt = new EditText(this);
        txt.setHint("要输入到被控端的文字"); txt.setTextColor(C_TEXT); txt.setTextSize(14);
        txtRow.addView(txt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView sendT = textBtn("发送文字", Color.WHITE, C_BRAND);
        sendT.setOnClickListener(v -> {
            String t = txt.getText().toString();
            if (!t.isEmpty()) { rcSend("text", rcLast[0], rcLast[1], "left", 1, "", t); txt.setText(""); }
        });
        txtRow.addView(sendT);
        box.addView(txtRow);
        new AlertDialog.Builder(this).setTitle("远控：连接与控制").setView(new ScrollView(this) {{ addView(box); }})
            .setNegativeButton("关闭", null).show();
    }

    private final double[] rcLast = new double[]{0.5, 0.5};

    private void rcSend(String action, double x, double y, String button, int delta, String key, String text) {
        if (rcSession == null || rcSession.isEmpty()) { toast("先建立或选中一个远控会话（需先在「生成邀请」或网页端拿到邀请）"); return; }
        if (conv.isEmpty()) { toast("先选一位好友"); return; }
        rcLast[0] = x; rcLast[1] = y;
        JSONObject b = new JSONObject();
        try {
            b.put("conv", conv); b.put("session", rcSession); b.put("action", action);
            b.put("x", x); b.put("y", y); b.put("button", button); b.put("delta", delta);
            if (!key.isEmpty()) b.put("key", key);
            if (!text.isEmpty()) b.put("text", text);
        } catch (Throwable t) { return; }
        api("POST", "/api/remote/input", b, r -> {
            if (r != null && r.optBoolean("ok")) toast("已发送：" + action);
            else toast("输入失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
        });
    }

    private String enc(String s) {
        try { return URLEncoder.encode(s, "UTF-8"); } catch (Throwable t) { return s; }
    }

    private String queryDisplayName(Uri uri) {
        String nm = "upload.bin";
        try {
            Cursor cur = getContentResolver().query(uri, null, null, null, null);
            if (cur != null) {
                try {
                    int idx = cur.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                    if (idx >= 0 && cur.moveToFirst()) nm = cur.getString(idx);
                } finally { cur.close(); }
            }
        } catch (Throwable ignored) {}
        if (nm == null || nm.isEmpty()) nm = "upload.bin";
        return nm.replace('/', '_').replace('\\', '_').replace(':', '_');
    }

    private void pickSendMedia(String mime) {
        if (conv.isEmpty()) { toast("先在上面选一个好友或群"); return; }
        if (convKind != 2 && addrOf(conv).isEmpty()) { toast("这个好友还没有地址"); return; }
        try {
            Intent it = new Intent(Intent.ACTION_GET_CONTENT);
            it.setType(mime);
            it.addCategory(Intent.CATEGORY_OPENABLE);
            startActivityForResult(Intent.createChooser(it, "选择要发送的文件"), REQ_SEND_MEDIA);
        } catch (Throwable t) { toast("打不开选择器：" + t.getMessage()); }
    }

    private void emojiDialog() {
        final String[] emo = {"😀","😂","🤣","😊","😍","🥰","😎","🤔","😭","😡","👍","👎","👏","🙏","🎉","❤️","🔥","💯","🌹","🍺","🐶","🐱","🤖","🚀"};
        new AlertDialog.Builder(this).setTitle("表情包（点一下插入输入框）").setItems(emo, (d, w) -> {
            input.setText(input.getText().toString() + emo[w]);
            input.setSelection(input.length());
        }).show();
    }

    private void callMedia(String media) {
        if (conv.isEmpty() || convKind == 2) { toast("通话/看屏请先选一位好友"); return; }
        JSONObject body = new JSONObject();
        try { body.put("conv", conv); body.put("media", media); } catch (Throwable t) { return; }
        String label = "screen".equals(media) ? "观看对方屏幕（全屏）" : ("camera".equals(media) ? "查看摄像头（全屏）" : ("video".equals(media) ? "视频通话" : "语音通话"));
        api("POST", "/api/call", body, r -> {
            if (r != null && r.optBoolean("ok")) {
                toast("正在发起" + label + "…（采集/播放走本机外部 ffmpeg/ffplay 或设置里的命令）");
            } else {
                toast("发起失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            }
        });
    }

    private void callSettingsDialog() {
        api("GET", "/api/settings", null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取设置失败"); return; }
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setPadding(dp(18), dp(10), dp(18), dp(4));
            EditText ep = settingEdit(box, "接收方播放命令（call_player，默认 ffplay）", jstr(r, "call_player"));
            EditText ec = settingEdit(box, "本机音视频采集命令（call_capture，默认 ffmpeg）", jstr(r, "call_capture"));
            EditText es = settingEdit(box, "看屏采集命令（screen_capture）", jstr(r, "screen_capture"));
            EditText er = settingEdit(box, "被控端外部注入命令（remote_input_cmd，动作 JSON 在环境变量 FXQE_REMOTE_INPUT）", jstr(r, "remote_input_cmd"));
            new AlertDialog.Builder(this).setTitle("通话/外部程序设置").setView(box)
                .setPositiveButton("保存", (d, w) -> {
                    JSONObject b = new JSONObject();
                    try {
                        b.put("call_player", ep.getText().toString().trim());
                        b.put("call_capture", ec.getText().toString().trim());
                        b.put("screen_capture", es.getText().toString().trim());
                        b.put("remote_input_cmd", er.getText().toString().trim());
                    } catch (Throwable t) {}
                    api("POST", "/api/settings", b, x -> toast(x != null && x.optBoolean("ok") ? "已保存" : "保存失败"));
                }).setNegativeButton("取消", null).show();
        });
    }

    private EditText settingEdit(LinearLayout box, String label, String val) {
        TextView tv = new TextView(this);
        tv.setText(label); tv.setTextColor(C_SUB); tv.setTextSize(13);
        box.addView(tv);
        EditText e = new EditText(this);
        e.setText(val); e.setTextColor(C_TEXT); e.setTextSize(14); e.setHint("留空=用默认");
        box.addView(e);
        return e;
    }

    private void sendMediaUri(Uri uri) {
        final String wantConv = conv;
        new Thread(() -> {
            try {
                String nm = "media.bin";
                Cursor cur = getContentResolver().query(uri, null, null, null, null);
                if (cur != null) {
                    try {
                        int idx = cur.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                        if (idx >= 0 && cur.moveToFirst()) nm = cur.getString(idx);
                    } finally { cur.close(); }
                }
                if (nm == null || nm.isEmpty()) nm = "media.bin";
                final String fname = nm.replace('/', '_').replace('\\', '_').replace(':', '_');
                File cache = new File(getCacheDir(), "send_" + System.currentTimeMillis() + "_" + fname);
                InputStream is = getContentResolver().openInputStream(uri);
                FileOutputStream fos = new FileOutputStream(cache);
                byte[] buf = new byte[16384]; int n;
                while (is != null && (n = is.read(buf)) > 0) fos.write(buf, 0, n);
                if (is != null) is.close();
                fos.close();
                JSONObject body = new JSONObject();
                body.put("conv", wantConv);
                body.put("path", cache.getAbsolutePath());
                api("POST", "/api/file/send", body, r -> {
                    if (r != null && r.optBoolean("ok")) {
                        toast("已加密发送：" + fname);
                        lastChat = "";
                        loadMessages();
                    } else {
                        toast("发送失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                    }
                });
            } catch (Throwable t) {
                ui.post(() -> toast("发送失败：" + t.getMessage()));
            }
        }).start();
    }

    private void openLocalFile(String stored) {
        if (stored == null || stored.isEmpty()) { toast("没有本地文件"); return; }
        File f = new File(new File(dataDir(), "files"), stored);
        if (!f.isFile()) { toast("本地文件不存在（可能还在传输或已被清理）"); return; }
        String ext = stored.contains(".") ? stored.substring(stored.lastIndexOf('.') + 1).toLowerCase() : "";
        String mime = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
        if (mime == null) mime = "*/*";
        try {
            Uri u = Uri.parse("content://top.fxqe.app.files/" + Uri.encode(stored));
            Intent it = new Intent(Intent.ACTION_VIEW);
            it.setDataAndType(u, mime);
            it.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(it);
        } catch (Throwable t) {
            try {
                Intent sh = new Intent(Intent.ACTION_SEND);
                Uri u = Uri.parse("content://top.fxqe.app.files/" + Uri.encode(stored));
                sh.setType(mime);
                sh.putExtra(Intent.EXTRA_STREAM, u);
                sh.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivity(Intent.createChooser(sh, "用外部应用打开"));
            } catch (Throwable t2) {
                toast("没有可打开该文件的外部应用：" + t2.getMessage());
            }
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
    }

    /** 网页远控面板调用的安卓桥：开启/停止本机被控（MediaProjection 录屏授权 + 无障碍设置） */
    public class FxqeAndroidBridge {
        @JavascriptInterface public boolean hostCaptureRunning() { return FxqeScreenService.isRunning(); }
        @JavascriptInterface public boolean accessibilityReady() { return FxqeAccessibilityService.isReady(); }
        @JavascriptInterface public void startHostCapture() {
            runOnUiThread(() -> {
                if (FxqeScreenService.isRunning()) { toast("安卓被控端已在运行"); return; }
                try {
                    MediaProjectionManager mgr = (MediaProjectionManager) getSystemService(MEDIA_PROJECTION_SERVICE);
                    startActivityForResult(mgr.createScreenCaptureIntent(), REQ_MEDIA_PROJECTION);
                } catch (Throwable t) { toast("无法发起录屏授权：" + t.getMessage()); }
            });
        }
        @JavascriptInterface public void stopHostCapture() {
            runOnUiThread(() -> {
                try {
                    Intent si = new Intent(MainActivity.this, FxqeScreenService.class);
                    si.setAction(FxqeScreenService.ACTION_STOP);
                    startService(si);
                    toast("已停止安卓被控端");
                } catch (Throwable t) { toast("停止失败：" + t.getMessage()); }
            });
        }
        @JavascriptInterface public void ensureLocation() {
            runOnUiThread(() -> {
                try {
                    boolean ok = checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
                            || checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED;
                    if (!ok) requestPermissions(new String[]{Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION}, 707);
                } catch (Throwable ignored) {}
            });
        }
        @JavascriptInterface public void openAccessibilitySettings() {
            runOnUiThread(() -> {
                try {
                    Intent i = new Intent(android.provider.Settings.ACTION_ACCESSIBILITY_SETTINGS);
                    i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(i);
                    toast("请在无障碍列表里开启 FXQE");
                } catch (Throwable t) { toast("打不开无障碍设置：" + t.getMessage()); }
            });
        }
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        if (req == REQ_MEDIA_PROJECTION) {
            if (res == RESULT_OK && data != null) {
                try {
                    Intent si = new Intent(this, FxqeScreenService.class);
                    si.setAction(FxqeScreenService.ACTION_START);
                    si.putExtra("resultCode", res);
                    si.putExtra("data", data);
                    if (Build.VERSION.SDK_INT >= 26) startForegroundService(si); else startService(si);
                    toast("正在开启安卓被控端（屏幕共享）");
                } catch (Throwable t) { toast("启动被控端失败：" + t.getMessage()); }
            } else {
                toast("未授权录屏，安卓被控端未开启");
            }
            return;
        }
        super.onActivityResult(req, res, data);
        if (res != RESULT_OK || data == null) return;
        if (req == REQ_SCAN) {
            String txt = data.getStringExtra(ScannerActivity.EXTRA_TEXT);
            if (txt != null) handleScanned(pendingScanAction, txt);
        } else if (req == REQ_SAVE_FILE) {
            Uri uri = data.getData();
            if (uri == null) return;
            final String stored = pendingSaveStored, nm = pendingSaveName;
            new Thread(() -> {
                boolean ok = false; String err = "";
                try {
                    File src = new File(new File(dataDir(), "files"), stored);
                    InputStream in = new java.io.FileInputStream(src);
                    OutputStream out = getContentResolver().openOutputStream(uri, "w");
                    byte[] buf = new byte[65536]; int n; while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
                    out.flush(); out.close(); in.close(); ok = true;
                } catch (Throwable t) { err = String.valueOf(t.getMessage()); }
                final boolean fok = ok; final String ferr = err;
                runOnUiThread(() -> toast(fok ? "已保存到本机：" + nm : "保存失败：" + ferr));
            }, "fxqe-save").start();
        } else if (req == REQ_SHARE_UPLOAD) {
            Uri uri = data.getData();
            if (uri == null) return;
            final String nm = queryDisplayName(uri);
            new Thread(() -> {
                try {
                    InputStream in = getContentResolver().openInputStream(uri);
                    ByteArrayOutputStream bo = new ByteArrayOutputStream();
                    byte[] buf = new byte[65536]; int n; while ((n = in.read(buf)) > 0) bo.write(buf, 0, n);
                    in.close();
                    final byte[] bytes = bo.toByteArray();
                    String q = "/api/share/upload?conv=" + enc(shareConv) + "&share=" + enc(shareId) + "&path=" + enc(sharePath) + "&name=" + enc(nm);
                    rawPost(q, bytes, r -> {
                        if (r != null && r.optBoolean("ok")) { toast("已上传到对方文件夹：" + nm); showShareBrowser(); }
                        else toast("上传失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                    });
                } catch (Throwable t) { ui.post(() -> toast("读取要上传的文件失败：" + t.getMessage())); }
            }, "fxqe-share-up").start();
        } else if (req == REQ_SEND_MEDIA) {
            Uri uri = data.getData();
            if (uri != null) sendMediaUri(uri);
        } else if (req == REQ_GALLERY) {
            Uri uri = data.getData();
            if (uri == null) return;
            final String action = pendingScanAction;
            new Thread(() -> {
                String txt = null;
                try {
                    InputStream is = getContentResolver().openInputStream(uri);
                    Bitmap bmp = BitmapFactory.decodeStream(is);
                    if (is != null) is.close();
                    if (bmp != null) {
                        int w = bmp.getWidth(), h = bmp.getHeight();
                        int max = 1600;
                        if (w > max || h > max) {
                            float f = Math.min((float) max / w, (float) max / h);
                            Bitmap nb = Bitmap.createScaledBitmap(bmp, Math.max(1, (int) (w * f)), Math.max(1, (int) (h * f)), false);
                            if (nb != bmp) bmp.recycle();
                            bmp = nb;
                            w = bmp.getWidth(); h = bmp.getHeight();
                        }
                        int[] px = new int[w * h];
                        bmp.getPixels(px, 0, w, 0, 0, w, h);
                        RGBLuminanceSource src = new RGBLuminanceSource(w, h, px);
                        BinaryBitmap bb = new BinaryBitmap(new HybridBinarizer(src));
                        MultiFormatReader reader = new MultiFormatReader();
                        Map<DecodeHintType, Object> hints = new EnumMap<>(DecodeHintType.class);
                        hints.put(DecodeHintType.TRY_HARDER, Boolean.TRUE);
                        hints.put(DecodeHintType.CHARACTER_SET, "UTF-8");
                        reader.setHints(hints);
                        try {
                            Result rr = reader.decode(bb);
                            if (rr != null) txt = rr.getText();
                        } catch (Throwable ignored) {}
                        bmp.recycle();
                    }
                } catch (Throwable ignored) {}
                final String out = txt;
                runOnUiThread(() -> {
                    if (out == null || out.isEmpty()) toast("图片里没识别到二维码");
                    else handleScanned(action, out);
                });
            }, "fxqe-decode").start();
        }
    }

    private void handleScanned(String action, String text) {
        final String t = text == null ? "" : text.trim();
        if (t.isEmpty()) return;
        toast("识别到：" + (t.length() > 40 ? t.substring(0, 40) + "…" : t));
        if ("group".equals(action)) {
            joinGroupRaw(t);
        } else if ("invite".equals(action)) {
            joinInviteRaw(t);
        } else {
            if (t.startsWith("fxqe://invite/")) joinInviteRaw(t);
            else if (t.startsWith("fxqe://group/")) joinGroupRaw(t);
            else addFriendRaw(t);
        }
    }

    private void joinInviteRaw(String inv) {
        if (inv == null || inv.trim().isEmpty()) { toast("请先粘贴邀请码"); return; }
        try {
            JSONObject b = new JSONObject();
            b.put("invite", inv.trim());
            api("POST", "/api/invite/join", b, r -> {
                if (r != null && r.optBoolean("ok")) { toast("已通过邀请码加为好友"); lastSig = ""; refresh(); }
                else toast("加入失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            });
        } catch (Exception ignored) {}
    }

    private void inviteDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(18), dp(8), dp(18), 0);
        TextView tip = new TextView(this);
        tip.setText("一次性邀请码：1 小时内有效、用一次即失效。把二维码给对方扫，或把内容发给对方粘贴，对方加你后不需要暴露你的网络 ID。");
        tip.setTextColor(C_SUB);
        tip.setTextSize(13);
        box.addView(tip);
        final ImageView qrIv = new ImageView(this);
        qrIv.setVisibility(View.GONE);
        qrIv.setBackgroundColor(Color.WHITE);
        qrIv.setPadding(dp(6), dp(6), dp(6), dp(6));
        LinearLayout.LayoutParams qlp = new LinearLayout.LayoutParams(dp(220), dp(220));
        qlp.gravity = Gravity.CENTER_HORIZONTAL;
        qlp.topMargin = dp(8);
        box.addView(qrIv, qlp);
        final TextView out = new TextView(this);
        out.setTextColor(C_TEXT);
        out.setTextSize(12);
        out.setTextIsSelectable(true);
        out.setPadding(0, dp(6), 0, dp(4));
        out.setMaxLines(3);
        out.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        box.addView(out);
        final EditText joinIn = new EditText(this);
        joinIn.setHint("粘贴对方的邀请码 fxqe://invite/...");
        joinIn.setHintTextColor(C_SUB);
        joinIn.setTextColor(C_TEXT);
        joinIn.setSingleLine(true);
        box.addView(joinIn);
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        TextView gen = textBtn("生成邀请码", Color.WHITE, C_BRAND);
        gen.setOnClickListener(v -> api("POST", "/api/invite/create", new JSONObject(), r -> {
            if (r != null && r.optBoolean("ok")) {
                String qr = jstr(r, "qr");
                out.setText(qr);
                try {
                    String enc = URLEncoder.encode(qr, "UTF-8");
                    api("GET", "/api/qr?text=" + enc, null, rq -> {
                        if (rq != null && rq.optBoolean("ok")) {
                            Bitmap bm = qrBitmap(rq.optJSONArray("rows"), rq.optInt("size", 0));
                            if (bm != null) {
                                qrIv.setImageBitmap(bm);
                                qrIv.setVisibility(View.VISIBLE);
                            }
                        }
                    });
                } catch (Throwable ignored) {}
                copyText(qr, "已生成并复制邀请码");
            } else toast("生成失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
        }));
        TextView scan = textBtn("扫一扫加入", Color.WHITE, C_SOFT);
        scan.setOnClickListener(v -> chooseScan("invite"));
        TextView join = textBtn("用邀请码加", Color.WHITE, C_SOFT);
        join.setOnClickListener(v -> joinInviteRaw(joinIn.getText().toString()));
        for (TextView b : new TextView[]{gen, scan, join}) {
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            p.setMargins(dp(3), dp(6), dp(3), 0);
            row.addView(b, p);
        }
        row.setPadding(0, 0, 0, dp(4));
        box.addView(row);
        new AlertDialog.Builder(this)
            .setTitle("一次性邀请码")
            .setView(box)
            .setPositiveButton("关闭", null)
            .show();
    }

    private EditText makeInput(String hint) {
        EditText e = new EditText(this);
        e.setHint(hint);
        e.setHintTextColor(C_SUB);
        e.setTextColor(C_TEXT);
        return e;
    }

    private void addFriendRaw(String raw) {
        raw = raw == null ? "" : raw.trim();
        if (raw.isEmpty()) return;
        String pid = raw;
        String addr = "";
        if (!raw.contains("://")) {
            String[] parts = raw.split("\\s+");
            if (parts.length >= 2) { pid = parts[0]; addr = parts[1]; }
            else if (raw.contains(":")) { pid = ""; addr = raw; }
        }
        try {
            JSONObject b = new JSONObject();
            b.put("id", pid);
            b.put("addr", addr);
            api("POST", "/api/friends/add", b, r -> {
                if (r != null && r.optBoolean("ok")) {
                    toast("已添加好友：" + jstr(r, "name"));
                    lastSig = ""; refresh();
                } else toast("失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            });
        } catch (Throwable ignored) {}
    }

    private void addFriendDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(18), dp(8), dp(18), 0);
        TextView tip = new TextView(this);
        tip.setText("点「扫一扫」直接扫对方「我的二维码」，或从相册选二维码图片识别；也可以粘贴 fxqe://add/...，或填「对方网络 ID 空格 地址ip:端口」/只填地址。");
        tip.setTextColor(C_SUB);
        tip.setTextSize(13);
        box.addView(tip);
        final EditText in = makeInput("fxqe://add/... 或 网络ID 地址ip:端口");
        in.setSingleLine(false);
        in.setMaxLines(3);
        box.addView(in);
        new AlertDialog.Builder(this)
            .setTitle("加好友")
            .setView(box)
            .setNeutralButton("扫一扫", (d, w) -> chooseScan("friend"))
            .setPositiveButton("添加", (d, w) -> addFriendRaw(in.getText().toString()))
            .setNegativeButton("取消", null)
            .show();
    }

    private void createGroupDialog() {
        EditText e = makeInput("群名称");
        e.setSingleLine(true);
        new AlertDialog.Builder(this)
            .setTitle("创建群聊")
            .setView(e)
            .setPositiveButton("创建", (d, w) -> {
                String name = e.getText().toString().trim();
                if (name.isEmpty()) { toast("群名称不能为空"); return; }
                try {
                    JSONObject b = new JSONObject();
                    b.put("name", name);
                    api("POST", "/api/group", b, r -> {
                        if (r != null && r.optBoolean("ok")) { toast("已创建群聊：" + name); lastSig = ""; refresh(); }
                        else toast("创建失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                    });
                } catch (Exception ignored) {}
            })
            .setNegativeButton("取消", null)
            .show();
    }

    private void joinGroupRaw(String g) {
        g = g == null ? "" : g.trim();
        if (g.isEmpty()) return;
        JSONObject b = new JSONObject();
        try {
            if (g.contains("://")) {
                b.put("group", g);
            } else {
                String[] parts = g.split("\\s+", 2);
                b.put("group", parts[0]);
                b.put("addr", parts.length > 1 ? parts[1] : "");
            }
        } catch (Throwable t) { return; }
        api("POST", "/api/groups/join", b, r -> {
            if (r != null && r.optBoolean("ok")) { toast("已加群"); lastSig = ""; refresh(); }
            else toast("失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
        });
    }

    private void addGroupDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(18), dp(8), dp(18), 0);
        TextView tip = new TextView(this);
        tip.setText("点「扫一扫」直接扫群二维码 fxqe://group/...，也可从相册识别；或填「群ID 空格 群主地址ip:端口」。进群后在群聊列表长按该群可再次显示群二维码。");
        tip.setTextColor(C_SUB);
        tip.setTextSize(13);
        box.addView(tip);
        final EditText gIn = makeInput("fxqe://group/... 或 群ID 群主地址");
        gIn.setSingleLine(false);
        gIn.setMaxLines(3);
        box.addView(gIn);
        new AlertDialog.Builder(this)
            .setTitle("加入群聊")
            .setView(box)
            .setNeutralButton("扫一扫", (d, w) -> chooseScan("group"))
            .setPositiveButton("加入", (d, w) -> joinGroupRaw(gIn.getText().toString()))
            .setNegativeButton("取消", null)
            .show();
    }

    private void nicknameDialog() {
        EditText e = makeInput("新昵称（最多 24 个字）");
        e.setSingleLine(true);
        e.setText(myName);
        new AlertDialog.Builder(this)
            .setTitle("修改昵称")
            .setView(e)
            .setPositiveButton("保存", (d, w) -> {
                String name = e.getText().toString().trim();
                if (name.isEmpty()) { toast("昵称不能为空"); return; }
                try {
                    JSONObject b = new JSONObject();
                    b.put("name", name);
                    api("POST", "/api/profile", b, r -> {
                        if (r != null && r.optBoolean("ok")) { myName = name; loadMe(); toast("昵称已保存"); }
                        else toast("保存失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
                    });
                } catch (Exception ignored) {}
            })
            .setNegativeButton("取消", null)
            .show();
    }

    private void rendezvousDialog() {
        api("GET", "/api/settings", null, r -> {
            String cur = r == null ? "" : jstr(r, "rendezvous_server");
            EditText e = makeInput("汇聚服务器 host:port（留空=关闭）");
            e.setSingleLine(true);
            e.setText(cur);
            new AlertDialog.Builder(this)
                .setTitle("汇聚设置")
                .setMessage("双方填同一个汇聚服务器后，仅凭对方网络 ID 就能加好友。没有服务器可自建：fxqe rendezvous --port 12490")
                .setView(e)
                .setPositiveButton("保存", (d, w) -> {
                    try {
                        JSONObject b = new JSONObject();
                        b.put("rendezvous_server", e.getText().toString().trim());
                        api("POST", "/api/settings", b, r2 -> {
                            if (r2 != null && r2.optBoolean("ok")) toast("已保存汇聚服务器");
                            else toast("保存失败");
                        });
                    } catch (Exception ignored) {}
                })
                .setNegativeButton("取消", null)
                .show();
        });
    }

    // ---- 节点清单（EasyTier 节点） ----
    private static String normalizeNodeUrl(String raw) throws Exception {
        String u = raw.trim();
        if (!u.contains("://")) u = "tcp://" + u;
        int i = u.indexOf("://");
        String scheme = u.substring(0, i);
        String rest = u.substring(i + 3).trim();
        if (!(scheme.equals("tcp") || scheme.equals("udp") || scheme.equals("ws") || scheme.equals("wss") || scheme.equals("quic")))
            throw new Exception("不支持的协议：" + scheme + "（可用 tcp/udp/ws/wss/quic）");
        if (rest.isEmpty()) throw new Exception("主机不能为空");
        String hostPort = rest;
        int slash = hostPort.indexOf('/');
        if (slash >= 0) hostPort = hostPort.substring(0, slash);
        boolean hasPort = false;
        int colon = hostPort.lastIndexOf(':');
        if (colon > 0 && colon < hostPort.length() - 1) {
            try { Integer.parseInt(hostPort.substring(colon + 1)); hasPort = true; } catch (Throwable ignored) {}
        }
        if (!hasPort) {
            hostPort = hostPort + ":" + ((scheme.equals("ws") || scheme.equals("wss")) ? 443 : 11010);
        }
        return scheme + "://" + hostPort + (slash >= 0 ? rest.substring(slash) : "");
    }

    private void saveNodes(JSONArray list, String okMsg) {
        try {
            JSONObject b = new JSONObject();
            b.put("nodes", list);
            api("POST", "/api/nodes", b, r -> {
                if (r != null && r.optBoolean("ok")) {
                    toast(okMsg);
                    loadNodes();
                } else toast("保存失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            });
        } catch (Exception ignored) {}
    }

    private void addNodeDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(18), dp(8), dp(18), 0);
        TextView tip = new TextView(this);
        tip.setText("添加 EasyTier 节点到本机节点清单（可作中转）。地址如 tcp://1.2.3.4:11010，不写协议默认 tcp，不写端口默认 11010。");
        tip.setTextColor(C_SUB);
        tip.setTextSize(13);
        box.addView(tip);
        final EditText urlIn = makeInput("tcp://主机:端口（如 tcp://203.0.113.10:11010）");
        urlIn.setSingleLine(true);
        box.addView(urlIn);
        final EditText nameIn = makeInput("名称（可留空）");
        nameIn.setSingleLine(true);
        box.addView(nameIn);
        new AlertDialog.Builder(this)
            .setTitle("加节点")
            .setView(box)
            .setPositiveButton("添加", (d, w) -> {
                String raw = urlIn.getText().toString().trim();
                if (raw.isEmpty()) { toast("请填节点地址"); return; }
                final String url;
                try { url = normalizeNodeUrl(raw); }
                catch (Exception e) { toast(e.getMessage()); return; }
                final String nm = nameIn.getText().toString().trim();
                api("GET", "/api/nodes", null, r0 -> {
                    JSONArray base = (r0 != null && r0.optBoolean("ok")) ? r0.optJSONArray("nodes") : null;
                    JSONArray list = base == null ? new JSONArray() : base;
                    for (int i = 0; i < list.length(); i++) {
                        JSONObject n = list.optJSONObject(i);
                        if (n != null && url.equals(jstr(n, "url"))) { toast("这个地址已经在清单里"); return; }
                    }
                    try {
                        JSONObject n = new JSONObject();
                        n.put("url", url);
                        n.put("name", nm.isEmpty() ? url : nm);
                        n.put("source", "user");
                        n.put("relay", true);
                        n.put("enabled", true);
                        n.put("note", "手机端手动添加");
                        list.put(n);
                    } catch (Exception ignored) {}
                    saveNodes(list, "已加节点：" + url);
                });
            })
            .setNegativeButton("取消", null)
            .show();
    }

    private void nodeDialog(final String url) {
        final JSONObject target = new JSONObject();
        boolean enabled = true;
        try {
            for (int i = 0; i < nodes.length(); i++) {
                JSONObject n = nodes.optJSONObject(i);
                if (n != null && url.equals(jstr(n, "url"))) {
                    target.put("i", i);
                    enabled = n.optBoolean("enabled", true);
                    break;
                }
            }
            if (!target.has("i")) return;
        } catch (Exception e) { return; }
        String[] opts = {enabled ? "停用这条节点" : "启用这条节点", "设为可中转", "设为仅直连", "复制节点地址", "删除这条节点"};
        new AlertDialog.Builder(this)
            .setTitle(url)
            .setItems(opts, (d, which) -> {
                api("GET", "/api/nodes", null, r0 -> {
                    if (r0 == null || !r0.optBoolean("ok")) { toast("连不上本机界面服务"); return; }
                    JSONArray list = r0.optJSONArray("nodes");
                    if (list == null) return;
                    int idx = -1;
                    JSONObject cur = null;
                    for (int i = 0; i < list.length(); i++) {
                        JSONObject n = list.optJSONObject(i);
                        if (n != null && url.equals(jstr(n, "url"))) { idx = i; cur = n; break; }
                    }
                    if (cur == null) { toast("节点列表已变化，请刷新"); return; }
                    try {
                        String okMsg;
                        if (which == 0) {
                            cur.put("enabled", !cur.optBoolean("enabled", true));
                            okMsg = cur.optBoolean("enabled") ? "已启用" : "已停用";
                        } else if (which == 1) {
                            cur.put("relay", true); okMsg = "已设为可中转";
                        } else if (which == 2) {
                            cur.put("relay", false); okMsg = "已设为仅直连";
                        } else if (which == 3) {
                            copyText(url, "已复制节点地址"); return;
                        } else {
                            list.remove(idx); okMsg = "已删除节点";
                        }
                        list.put(idx, cur);
                    } catch (Exception ignored) {}
                    saveNodes(list, "已保存");
                });
            })
            .show();
    }

    private void probeNodes() {
        toast("正在探测节点（约 1~2 秒）…");
        api("POST", "/api/nodes/probe", new JSONObject(), r -> {
            if (r == null || !r.optBoolean("ok")) { toast("探测失败：连不上服务"); return; }
            JSONArray arr = r.optJSONArray("probe");
            probeState.clear();
            probeRtt.clear();
            int ok = 0, total = arr == null ? 0 : arr.length();
            for (int i = 0; i < arr.length(); i++) {
                JSONObject p = arr.optJSONObject(i);
                if (p == null) continue;
                String url = jstr(p, "url");
                String st = jstr(p, "state");
                if (st.isEmpty()) st = "unknown";
                probeState.put(url, st);
                if (p.has("rtt") && !p.isNull("rtt")) {
                    probeRtt.put(url, p.optLong("rtt"));
                }
                if ("ok".equals(st)) ok++;
            }
            lastSig = "";
            rebuildList();
            toast("探测完成：在线 " + ok + " / 共 " + total);
        });
    }

    private void doSync() {
        api("POST", "/api/sync", new JSONObject(), r -> {
            if (r != null && r.optBoolean("ok")) {
                JSONArray res = r.optJSONArray("results");
                toast("同步完成：" + (res == null ? 0 : res.length()) + " 个节点");
                lastSig = "";
                refresh();
            } else {
                toast("同步失败：" + (r == null ? "连不上服务" : jstr(r, "error")));
            }
        });
    }

    private GradientDrawable roundBg(int color, int radiusDp, int strokeColor, int strokeDp) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        g.setCornerRadius(dp(radiusDp));
        if (strokeDp > 0) g.setStroke(dp(strokeDp), strokeColor);
        return g;
    }

    private TextView splashText(String text, int sp, int color, boolean bold) {
        TextView t = new TextView(this);
        t.setText(text);
        t.setTextSize(sp);
        t.setTextColor(color);
        t.setGravity(Gravity.CENTER);
        if (bold) t.setTypeface(Typeface.DEFAULT_BOLD);
        return t;
    }

    /**
     * 开发者信息卡：仅从「更多 → 帮助」打开（5 行 + 关闭按钮）；
     * 帮助时显示同一张卡并多第 5 行「有问题请联系我 QQ」，点「关闭」后继续原流程。
     */
    private void showDeveloperCard(final boolean help, final Runnable onDone) {
        final ViewGroup content = findViewById(android.R.id.content);
        final FrameLayout overlay = new FrameLayout(this);
        overlay.setClickable(true);
        GradientDrawable bg = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
            new int[]{Color.parseColor("#E2F4FF"), Color.parseColor("#F5FAFF"), Color.parseColor("#E6F1FF")});
        overlay.setBackground(bg);

        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setGravity(Gravity.CENTER_HORIZONTAL);
        card.setPadding(dp(24), dp(26), dp(24), dp(24));
        card.setBackground(roundBg(Color.WHITE, 26, Color.parseColor("#D7EBFF"), 1));
        card.setElevation(dp(14));

        TextView role = splashText("软 件 开 发 者", 13, Color.parseColor("#3D7FB5"), true);
        role.setLetterSpacing(0.22f);
        role.setPadding(dp(14), dp(5), dp(14), dp(5));
        role.setBackground(roundBg(Color.parseColor("#EAF6FF"), 999, 0, 0));
        card.addView(role);

        TextView name = splashText("xhy", 62, Color.parseColor("#0099FF"), true);
        name.setIncludeFontPadding(false);
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        nlp.topMargin = dp(6); nlp.bottomMargin = dp(8);
        card.addView(name, nlp);

        TextView mail = splashText("QQ3623149967@qq.com", 18, Color.parseColor("#22364F"), true);
        card.addView(mail);

        TextView qq = splashText("QQ3623149967", 18, Color.parseColor("#0B6FC2"), true);
        LinearLayout.LayoutParams qlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        qlp.topMargin = dp(4);
        card.addView(qq, qlp);

        final FrameLayout fillWrap = new FrameLayout(this);
        final View fill = new View(this);
        final int barW = dp(220);
        fill.setBackground(roundBg(Color.parseColor("#0099FF"), 99, 0, 0));
        fillWrap.setBackground(roundBg(Color.parseColor("#E7F1FB"), 99, 0, 0));
        fillWrap.addView(fill, new FrameLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT));

        final Runnable dismiss = () -> {
            if (overlay.getParent() == null) return;
            overlay.animate().alpha(0f).setDuration(260).withEndAction(() -> {
                try { content.removeView(overlay); } catch (Throwable ignored) {}
                if (onDone != null) onDone.run();
            }).start();
        };

        if (help) {
            TextView contact = splashText("有问题请联系我 QQ", 18, Color.parseColor("#0086E6"), true);
            contact.setBackground(roundBg(Color.parseColor("#E8F6FF"), 14, Color.parseColor("#C9E8FF"), 1));
            contact.setPadding(dp(16), dp(9), dp(16), dp(9));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.topMargin = dp(14); clp.bottomMargin = dp(8);
            card.addView(contact, clp);

            TextView close = splashText("关闭", 15, Color.WHITE, true);
            close.setBackground(roundBg(Color.parseColor("#0099FF"), 14, 0, 0));
            close.setPadding(dp(34), dp(10), dp(34), dp(10));
            close.setOnClickListener(v -> dismiss.run());
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            blp.topMargin = dp(18);
            card.addView(close, blp);
        } else {
            LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(barW, dp(5));
            plp.topMargin = dp(24);
            card.addView(fillWrap, plp);

            final long start = android.os.SystemClock.uptimeMillis();
            final Handler h = new Handler(Looper.getMainLooper());
            h.post(new Runnable() {
                @Override public void run() {
                    if (overlay.getParent() == null) return;
                    long dt = android.os.SystemClock.uptimeMillis() - start;
                    if (dt >= 5000) { dismiss.run(); return; }
                    int w = (int) (barW * dt / 5000f);
                    ViewGroup.LayoutParams fp = fill.getLayoutParams();
                    fp.width = w;
                    fill.setLayoutParams(fp);
                    h.postDelayed(this, 33);
                }
            });
        }

        FrameLayout.LayoutParams cl = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        cl.gravity = Gravity.CENTER;
        cl.setMargins(dp(20), 0, dp(20), 0);
        overlay.addView(card, cl);
        content.addView(overlay, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
    }

    private void helpDialog() {
        // 与电脑端一致：点帮助先弹出含第 5 行的开发者卡，关闭后继续显示快速上手
        showDeveloperCard(true, this::showHelpTextDialog);
    }

    private void showHelpTextDialog() {
        String help =
            "FXQE 快速上手（安卓）\n\n"
            + "【加好友】好友页点「我的二维码」会显示真实可扫的二维码；加好友窗口点「扫一扫」可相机扫码或从相册识图，也可粘贴 fxqe://add/… 或填「网络ID 地址ip:端口」。\n\n"
            + "【邀请码】好友页「邀请码」：生成一次性邀请码（1 小时、用一次失效）发给对方，对方粘贴即可加你，不必暴露网络 ID。\n\n"
            + "【群聊】群聊页「加入群聊」可扫群二维码或粘贴 fxqe://group/…；「创建群聊」填群名；群聊列表长按某个群可显示群二维码。\n\n"
            + "【节点】节点页「＋ 加节点」添加 EasyTier 中转节点（tcp://主机:端口），「探测在线」实测哪些能用；点某条节点可启用/停用/设为可中转或仅直连/删除。\n\n"
            + "【汇聚服务器】更多 → 汇聚设置，双方填同一个 host:port 后仅凭网络 ID 就能互加。服务器可用 fxqe rendezvous --port 12490 自建。\n\n"
            + "【加密】单聊走自研棘轮会话（FXQE DR v1）；群聊走群密钥。消息前的 [ENC加密] 表示密文；[已验] 表示对方公钥指纹已核对。\n\n"
            + "【启动密码】每次打开都要输入，用于解密本机身份私钥；忘记无法找回。\n\n"
            + "【完整说明】电脑端浏览器访问网页界面的 /help，或 fxqe doc 导出使用说明.html。\n\n"
            + "软件开发者：xhy\nQQ3623149967@qq.com · QQ3623149967\n有问题请联系我 QQ";
        new AlertDialog.Builder(this)
            .setTitle("FXQE 帮助")
            .setMessage(help)
            .setPositiveButton("知道了", null)
            .show();
    }

    // ------------------------------------------------------------------
    // 高级面板（与网页版 / Windows 完整功能面板同一水平线，全部原生控件）
    // ------------------------------------------------------------------
    private EditText fieldHint(String hint) { EditText e = new EditText(this); e.setHint(hint); return e; }
    private EditText fieldVal(String hint, String value) { EditText e = new EditText(this); e.setHint(hint); e.setText(value == null ? "" : value); return e; }

    /** 全局搜索：本机解密后按关键词搜索全部会话消息，点结果直接跳转到对应会话 */
    private void searchDialog() {
        final EditText q = fieldHint("输入关键词（全部好友/群聊消息，本机解密后搜索）");
        new AlertDialog.Builder(this).setTitle("🔍 全局搜索聊天记录").setView(q)
            .setPositiveButton("搜索", (d, w) -> {
                String kw = q.getText().toString().trim();
                if (kw.isEmpty()) return;
                String ek; try { ek = URLEncoder.encode(kw, "UTF-8"); } catch (Throwable t) { ek = kw; }
                toast("搜索中…");
                api("GET", "/api/search?q=" + ek, null, r -> {
                    if (r == null || !r.optBoolean("ok")) { toast("搜索失败：连不上本机服务"); return; }
                    JSONArray items = r.optJSONArray("items");
                    final int n = items == null ? 0 : items.length();
                    if (n == 0) { toast("没有找到包含「" + kw + "」的消息"); return; }
                    String[] labels = new String[n];
                    for (int i = 0; i < n; i++) {
                        JSONObject it = items.optJSONObject(i);
                        labels[i] = "【" + jstr(it, "conv_name") + "】" + jstr(it, "sender_name") + "：" + jstr(it, "text");
                    }
                    new AlertDialog.Builder(this).setTitle("找到 " + n + " 条结果 · 点一条跳转到会话").setItems(labels, (dd, i) -> {
                        JSONObject it = items.optJSONObject(i);
                        if (it == null) return;
                        conv = jstr(it, "conv"); lastChat = "";
                        loadMessages(); toast("已切换到会话：" + jstr(it, "conv_name"));
                    }).setNegativeButton("关闭", null).show();
                });
            }).setNegativeButton("取消", null).show();
    }

    /** 日历：列出全部日程，可新建、查看、删除 */
    private void calendarDialog() {
        api("GET", "/api/calendar", null, r -> {
            JSONArray arr = r == null ? null : r.optJSONArray("items");
            final JSONArray items = arr == null ? new JSONArray() : arr;
            final int n = items.length();
            String[] labels = new String[n + 1];
            labels[0] = "＋ 新建日程";
            for (int i = 0; i < n; i++) {
                JSONObject e = items.optJSONObject(i);
                String t = jstr(e, "time");
                labels[i + 1] = "📅 " + jstr(e, "date") + (t.isEmpty() ? " 全天" : " " + t) + "  " + jstr(e, "title") + (jstr(e, "note").isEmpty() ? "" : "（" + jstr(e, "note") + "）");
            }
            new AlertDialog.Builder(this).setTitle("📅 日历日程（" + n + " 条）").setItems(labels, (d, i) -> {
                if (i == 0) calendarAddDialog(); else calendarEventDetail(items.optJSONObject(i - 1));
            }).setNegativeButton("关闭", null).show();
        });
    }
    private void calendarAddDialog() {
        LinearLayout box = new LinearLayout(this); box.setOrientation(LinearLayout.VERTICAL);
        final EditText title = fieldHint("日程标题（必填）");
        final EditText date = fieldHint("日期 YYYY-MM-DD（留空=今天）");
        final EditText time = fieldHint("时间 HH:MM（留空=全天）");
        final EditText note = fieldHint("备注（可空）");
        box.addView(title); box.addView(date); box.addView(time); box.addView(note);
        new AlertDialog.Builder(this).setTitle("新建日程").setView(box)
            .setPositiveButton("保存", (d, w) -> {
                String t = title.getText().toString().trim();
                if (t.isEmpty()) { toast("标题不能为空"); return; }
                String dt = date.getText().toString().trim();
                if (dt.isEmpty()) dt = new java.text.SimpleDateFormat("yyyy-MM-dd", java.util.Locale.US).format(new java.util.Date());
                try {
                    JSONObject b = new JSONObject();
                    b.put("title", t); b.put("date", dt); b.put("time", time.getText().toString().trim()); b.put("note", note.getText().toString().trim());
                    api("POST", "/api/calendar/add", b, rr -> {
                        toast(rr != null && rr.optBoolean("ok") ? "已保存日程" : "保存失败：" + (rr == null ? "连不上服务" : jstr(rr, "error")));
                        if (rr != null && rr.optBoolean("ok")) calendarDialog();
                    });
                } catch (Throwable x) {}
            }).setNegativeButton("取消", null).show();
    }
    private void calendarEventDetail(JSONObject e) {
        if (e == null) return;
        String msg = jstr(e, "date") + (jstr(e, "time").isEmpty() ? " 全天" : " " + jstr(e, "time")) + "\n\n" + jstr(e, "note")
            + (jstr(e, "conv").isEmpty() ? "" : "\n\n关联会话：" + jstr(e, "conv"));
        new AlertDialog.Builder(this).setTitle("📅 " + jstr(e, "title")).setMessage(msg)
            .setPositiveButton("删除", (d, w) -> {
                try {
                    JSONObject b = new JSONObject(); b.put("id", jstr(e, "id"));
                    api("POST", "/api/calendar/remove", b, rr -> { toast("已删除日程"); calendarDialog(); });
                } catch (Throwable x) {}
            }).setNegativeButton("关闭", null).show();
    }

    /** 小程序中心：列出已安装小程序（标注是否含 WASM），可查看详情/权限、删除 */
    private void miniappsDialog() {
        api("GET", "/api/miniapps", null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取小程序列表失败"); return; }
            JSONArray arr = r.optJSONArray("apps");
            final int n = arr == null ? 0 : arr.length();
            if (n == 0) { toast("还没有小程序：可在电脑端完整功能面板导入，或调用 POST /api/miniapps/register"); }
            String[] labels = new String[n + 1];
            labels[0] = "ℹ 小程序说明（WASM 沙箱 / 谨慎运行提示）";
            for (int i = 0; i < n; i++) {
                JSONObject m = arr.optJSONObject(i);
                labels[i + 1] = (m != null && m.optBoolean("has_wasm") ? "⚙ " : "🧩 ") + jstr(m, "name") + "  v" + jstr(m, "version") + (m != null && m.optBoolean("builtin") ? "（内置）" : "");
            }
            new AlertDialog.Builder(this).setTitle("🧩 小程序（" + n + " 个）").setItems(labels, (d, i) -> {
                if (i == 0) {
                    new AlertDialog.Builder(this).setTitle("小程序说明").setMessage(
                        "FXQE 小程序对标微信小程序能力：中心管理、沙箱权限、本地存储、事件总线、页面渲染。\n\n"
                        + "· WASM 高性能小程序：支持 Rust / C / C++ 编译的 .wasm 模块。\n"
                        + "· 可执行 / 非 WASM 小程序运行前会弹出风险确认，请只运行信任来源的小程序。\n"
                        + "· 安卓端可查看/管理已安装小程序；页面渲染类小程序建议在电脑端完整功能面板运行。").setPositiveButton("知道了", null).show();
                    return;
                }
                JSONObject m = arr.optJSONObject(i - 1);
                if (m == null) return;
                String info = "ID：" + jstr(m, "id") + "\n版本：" + jstr(m, "version") + "\n作者：" + jstr(m, "author")
                    + "\n描述：" + jstr(m, "description") + "\n入口：" + jstr(m, "entry")
                    + "\n" + (m.optBoolean("has_wasm") ? "含 WASM 高性能模块" : "普通小程序") + "\n权限：" + m.optJSONArray("permissions");
                new AlertDialog.Builder(this).setTitle("🧩 " + jstr(m, "name")).setMessage(info)
                    .setPositiveButton("删除", (dd, ww) -> {
                        try {
                            JSONObject b = new JSONObject(); b.put("id", jstr(m, "id"));
                            api("POST", "/api/miniapps/remove", b, rr -> toast(rr != null && rr.optBoolean("ok") ? "已删除小程序" : "删除失败"));
                        } catch (Throwable x) {}
                    }).setNegativeButton("关闭", null).show();
            }).setNegativeButton("关闭", null).show();
        });
    }

    /** Matrix 联邦互通：配置、测试、加入房间、发送、同步、查看历史、清空 */
    private void matrixDialog() {
        api("GET", "/api/matrix", null, cfg -> {
            String[] opts = {"⚙ 配置 / 修改（Homeserver / Token / UserID / RoomID）", "🔌 测试连接（whoami）", "🚪 加入房间（#alias:server 或 !roomid）",
                "✉ 发送消息到房间", "🔄 拉取新消息（sync）", "📜 查看历史消息", "🧹 清空 Matrix 配置"};
            String sub = cfg == null ? "读取失败" : ("服务器：" + jstr(cfg, "homeserver") + "\n账号：" + jstr(cfg, "user_id") + "\n房间：" + jstr(cfg, "room_id") + "\nToken：" + (cfg.optBoolean("token_set") ? "已保存" : "未设置"));
            new AlertDialog.Builder(this).setTitle("🌐 Matrix 联邦互通").setMessage(sub).setItems(opts, (d, which) -> {
                if (which == 0) matrixConfigDialog(cfg);
                else if (which == 1) api("POST", "/api/matrix/test", new JSONObject(), r -> toast(r != null && r.optBoolean("ok") ? ("连接正常，账号：" + jstr(r, "user_id")) : ("连接失败：" + (r == null ? "连不上服务" : jstr(r, "error")))));
                else if (which == 2) matrixInputDialog("加入房间", "房间别名或 ID（如 #room:matrix.org）", txt -> {
                    try { JSONObject b = new JSONObject(); b.put("room", txt); api("POST", "/api/matrix/join", b, r -> toast(r != null && r.optBoolean("ok") ? ("已加入：" + jstr(r, "room_id")) : ("加入失败：" + (r == null ? "连不上服务" : jstr(r, "error"))))); } catch (Throwable x) {}
                });
                else if (which == 3) matrixInputDialog("发送到房间", "消息内容（发到已配置房间）", txt -> {
                    try { JSONObject b = new JSONObject(); b.put("room", cfg == null ? "" : jstr(cfg, "room_id")); b.put("text", txt); api("POST", "/api/matrix/send", b, r -> toast(r != null && r.optBoolean("ok") ? "已发送到 Matrix" : ("发送失败：" + (r == null ? "连不上服务" : jstr(r, "error"))))); } catch (Throwable x) {}
                });
                else if (which == 4) api("GET", "/api/matrix/sync", null, r -> {
                    if (r == null || !r.optBoolean("ok")) { toast("同步失败：" + (r == null ? "连不上服务" : jstr(r, "error"))); return; }
                    toast("Matrix 同步完成"); matrixHistoryDialog();
                });
                else if (which == 5) matrixHistoryDialog();
                else if (which == 6) api("POST", "/api/matrix/clear", new JSONObject(), r -> toast(r != null && r.optBoolean("ok") ? "已清空 Matrix 配置与历史" : "清空失败"));
            }).setNegativeButton("关闭", null).show();
        });
    }
    private interface StrCb { void on(String s); }
    private void matrixInputDialog(String title, String hint, StrCb cb) {
        final EditText e = fieldHint(hint);
        new AlertDialog.Builder(this).setTitle(title).setView(e)
            .setPositiveButton("确定", (d, w) -> { String t = e.getText().toString(); if (!t.isEmpty()) cb.on(t); })
            .setNegativeButton("取消", null).show();
    }
    private void matrixConfigDialog(JSONObject cfg) {
        LinearLayout box = new LinearLayout(this); box.setOrientation(LinearLayout.VERTICAL);
        final EditText hs = fieldVal("Homeserver，如 https://matrix.org", jstr(cfg, "homeserver"));
        final EditText tk = fieldHint("Access Token（留空=保持原 Token）");
        final EditText uid = fieldVal("UserID，如 @xhy:matrix.org", jstr(cfg, "user_id"));
        final EditText rid = fieldVal("RoomID，如 !abc:matrix.org", jstr(cfg, "room_id"));
        box.addView(hs); box.addView(tk); box.addView(uid); box.addView(rid);
        new AlertDialog.Builder(this).setTitle("Matrix 配置").setView(box)
            .setPositiveButton("保存", (d, w) -> {
                try {
                    JSONObject b = new JSONObject();
                    b.put("homeserver", hs.getText().toString().trim()); b.put("token", tk.getText().toString().trim());
                    b.put("user_id", uid.getText().toString().trim()); b.put("room_id", rid.getText().toString().trim());
                    api("POST", "/api/matrix/config", b, r -> toast(r != null && r.optBoolean("ok") ? "Matrix 配置已保存" : ("保存失败：" + (r == null ? "连不上服务" : jstr(r, "error")))));
                } catch (Throwable x) {}
            }).setNegativeButton("取消", null).show();
    }
    private void matrixHistoryDialog() {
        api("GET", "/api/matrix/history", null, r -> {
            JSONArray arr = r == null ? null : r.optJSONArray("items");
            if (arr == null || arr.length() == 0) { toast("Matrix 历史暂无消息"); return; }
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < arr.length(); i++) {
                JSONObject m = arr.optJSONObject(i);
                if (m == null) continue;
                sb.append(jstr(m, "sender")).append("：").append(jstr(m, "text")).append("\n");
            }
            new AlertDialog.Builder(this).setTitle("🌐 Matrix 历史消息").setMessage(sb.toString()).setPositiveButton("关闭", null).show();
        });
    }

    /** 话题线程：列出当前会话全部消息，点一条即可在该消息下回复（发到同一话题） */
    private void threadsDialog() {
        if (conv.isEmpty()) { toast("先在好友/群聊页打开一个会话，再进入话题线程"); return; }
        String e; try { e = URLEncoder.encode(conv, "UTF-8"); } catch (Throwable t) { e = conv; }
        api("GET", "/api/messages?conv=" + e, null, r -> {
            if (r == null || !r.optBoolean("ok")) { toast("读取消息失败"); return; }
            JSONArray arr = r.optJSONArray("messages");
            final int n = arr == null ? 0 : arr.length();
            if (n == 0) { toast("当前会话还没有消息"); return; }
            final JSONArray msgs = arr;
            String[] labels = new String[n];
            for (int i = 0; i < n; i++) {
                JSONObject m = msgs.optJSONObject(i);
                String th = jstr(m, "thread");
                String txt = jstr(m, "text");
                if (txt.length() > 40) txt = txt.substring(0, 40) + "…";
                labels[i] = (th.isEmpty() ? "💬 " : "↪ 话题回复 · ") + nameOf(jstr(m, "sender")) + "：" + txt;
            }
            new AlertDialog.Builder(this).setTitle("🧵 话题线程（点一条消息 = 在该消息下回复）").setItems(labels, (d, i) -> {
                JSONObject m = msgs.optJSONObject(i);
                if (m == null) return;
                final String root = jstr(m, "uuid");
                String txt = jstr(m, "text");
                final EditText reply = fieldHint("回复这个话题：" + (txt.length() > 20 ? txt.substring(0, 20) + "…" : txt));
                new AlertDialog.Builder(this).setTitle("🧵 回复话题").setView(reply)
                    .setPositiveButton("发送", (dd, ww) -> {
                        String rt = reply.getText().toString().trim();
                        if (rt.isEmpty()) return;
                        try {
                            JSONObject b = new JSONObject(); b.put("conv", conv); b.put("text", rt); b.put("thread", root);
                            api("POST", "/api/send", b, rr -> {
                                if (rr != null && rr.optBoolean("ok")) { toast("已回复到话题"); lastChat = ""; loadMessages(); }
                                else toast("发送失败：" + (rr == null ? "连不上服务" : jstr(rr, "error")));
                            });
                        } catch (Throwable x) {}
                    }).setNegativeButton("取消", null).show();
            }).setNegativeButton("关闭", null).show();
        });
    }

    /** 通话工具 FFmpeg：检查本机/内置状态，一键下载安装 */
    private void ffmpegDialog() {
        api("GET", "/api/call/ffmpeg", null, r -> {
            String msg; boolean ok = false;
            if (r == null || !r.optBoolean("ok")) msg = "读取状态失败";
            else {
                ok = r.optBoolean("ffmpeg") && r.optBoolean("ffplay");
                JSONObject ins = r.optJSONObject("install");
                msg = (ok ? "✅ FFmpeg 已就绪" + (r.optBoolean("bundled") ? "（内置/已下载：" + jstr(r, "ffmpeg_path") + "）" : "（使用系统 FFmpeg）")
                          : "⚠ 未找到 FFmpeg：语音/视频/看屏/摄像头需要它，点“一键安装”自动下载到本机数据目录（约 80~160MB）。")
                    + (ins != null && !jstr(ins, "message").isEmpty() ? "\n\n" + jstr(ins, "message") : "");
            }
            AlertDialog.Builder b = new AlertDialog.Builder(this).setTitle("⬇ 通话工具 FFmpeg").setMessage(msg).setNegativeButton("关闭", null);
            if (!ok) b.setPositiveButton("一键安装", (d, w) -> api("POST", "/api/call/ffmpeg/install", new JSONObject(), rr ->
                toast(rr != null && rr.optBoolean("ok") ? "已开始下载安装 FFmpeg，完成后重新打开本页查看" : ("启动失败：" + (rr == null ? "连不上服务" : jstr(rr, "error"))))));
            b.show();
        });
    }

    @Override
    public void onBackPressed() {
        new AlertDialog.Builder(this)
            .setTitle("FXQE")
            .setMessage("要退出 FXQE 吗？（消息接收会随应用停止）")
            .setPositiveButton("退出", (d, w) -> exitApp())
            .setNegativeButton("继续使用", null)
            .show();
    }
}
