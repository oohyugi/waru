package dev.waru.helper;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.graphics.Point;
import android.graphics.Rect;
import android.os.Build;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Xml;
import android.view.Display;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.lang.reflect.Constructor;
import java.nio.charset.StandardCharsets;
import org.xmlpull.v1.XmlSerializer;

/**
 * waru. hierarchy helper: one UiAutomation connection kept open for the lifetime of
 * the process, serving accessibility dumps over stdin/stdout.
 *
 * <p>Started by waru through {@code adb shell -T ... app_process}. Protocol, one request per
 * line:
 *
 * <pre>
 *   dump [idle_ms]  ->  "OK &lt;byte count&gt;\n" + XML   |   "ERR &lt;message&gt;\n"
 *   quit            ->  exits
 * </pre>
 *
 * <p>Started with the argument {@code apps} instead, it prints the apps a launcher shows,
 * one {@code package<TAB>label} per line, and exits without connecting UiAutomation (so it
 * can run while another helper holds the connection).
 *
 * The XML matches {@code uiautomator dump} (AccessibilityNodeInfoDumper) attribute for
 * attribute. The process exits on stdin EOF, after {@link #IDLE_EXIT_MS} without requests,
 * or when a dump hangs, so the accessibility connection is never left registered.
 */
public final class Main {
    static final String VERSION = "2";
    static final long IDLE_EXIT_MS = 60_000;
    static final long DUMP_HANG_MS = 15_000;
    static final int MAX_NODES = 50_000;
    static final int MAX_DEPTH = 500;
    // UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES: keep TalkBack etc. running.
    static final int FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES = 1;
    // AccessibilityNodeInfo.FLAG_PREFETCH_DESCENDANTS_HYBRID (API 33).
    static final int PREFETCH_HYBRID = 0x8;

    static volatile long lastRequest = SystemClock.uptimeMillis();
    static volatile long dumpStarted = 0;

    public static void main(String[] args) throws Exception {
        OutputStream out = new FileOutputStream(FileDescriptor.out);
        if (args.length > 0 && args[0].equals("apps")) {
            try {
                apps(out);
                System.exit(0);
            } catch (Throwable t) {
                reply(out, "ERR " + describe(t) + "\n");
                System.exit(2);
            }
            return;
        }
        UiAutomation ua;
        try {
            // AccessibilityInteractionClient binds its handler to the main looper, as in
            // the uiautomator launcher.
            Looper.prepareMainLooper();
            HandlerThread thread = new HandlerThread("waru-uiautomation");
            thread.start();
            ua = connect(thread.getLooper());
        } catch (Throwable t) {
            reply(out, "ERR connect: " + describe(t) + "\n");
            System.exit(2);
            return;
        }
        startWatchdog();
        reply(out, "READY " + VERSION + " " + Build.VERSION.SDK_INT + "\n");
        BufferedReader in =
                new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = in.readLine()) != null) {
            lastRequest = SystemClock.uptimeMillis();
            String[] parts = line.trim().split("\\s+");
            if (parts[0].equals("quit")) break;
            if (!parts[0].equals("dump")) {
                reply(out, "ERR unknown request\n");
                continue;
            }
            long idle = parts.length > 1 ? parseLong(parts[1]) : 0;
            byte[] xml;
            dumpStarted = SystemClock.uptimeMillis();
            try {
                xml = dump(ua, idle);
            } catch (Throwable t) {
                reply(out, "ERR " + describe(t) + "\n");
                continue;
            } finally {
                dumpStarted = 0;
                lastRequest = SystemClock.uptimeMillis();
            }
            out.write(("OK " + xml.length + "\n").getBytes(StandardCharsets.US_ASCII));
            out.write(xml);
            out.flush();
        }
        try {
            UiAutomation.class.getMethod("disconnect").invoke(ua);
        } catch (Throwable ignored) {
        }
        System.exit(0);
    }

    /** Launcher apps with the label the user sees under the icon. */
    static void apps(OutputStream out) throws Exception {
        Looper.prepareMainLooper();
        Class<?> at = Class.forName("android.app.ActivityThread");
        Object thread = at.getMethod("systemMain").invoke(null);
        android.content.Context context =
                (android.content.Context) at.getMethod("getSystemContext").invoke(thread);
        android.content.pm.PackageManager pm = context.getPackageManager();
        android.content.Intent intent =
                new android.content.Intent(android.content.Intent.ACTION_MAIN)
                        .addCategory(android.content.Intent.CATEGORY_LAUNCHER);
        StringBuilder text = new StringBuilder();
        java.util.Set<String> seen = new java.util.HashSet<>();
        for (android.content.pm.ResolveInfo r : pm.queryIntentActivities(intent, 0)) {
            String pkg = r.activityInfo.packageName;
            if (!seen.add(pkg)) continue;
            CharSequence label = r.loadLabel(pm);
            String name = label == null ? pkg : label.toString().replaceAll("[\\t\\r\\n]", " ");
            text.append(pkg).append('\t').append(name).append('\n');
        }
        byte[] bytes = text.toString().getBytes(StandardCharsets.UTF_8);
        out.write(("OK " + bytes.length + "\n").getBytes(StandardCharsets.US_ASCII));
        out.write(bytes);
        out.flush();
    }

    static UiAutomation connect(Looper looper) throws Exception {
        Object connection =
                Class.forName("android.app.UiAutomationConnection").getConstructor().newInstance();
        Class<?> iface = Class.forName("android.app.IUiAutomationConnection");
        Constructor<UiAutomation> ctor = UiAutomation.class.getConstructor(Looper.class, iface);
        UiAutomation ua = ctor.newInstance(looper, connection);
        UiAutomation.class
                .getMethod("connect", int.class)
                .invoke(ua, FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        // Same as `uiautomator dump` without --compressed.
        AccessibilityServiceInfo info = ua.getServiceInfo();
        if (info != null) {
            info.flags |=
                    AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS
                            | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
                            // Lets findRoot fall back to the window list.
                            | AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS;
            // The cache is cleared before every dump (API 34+), so events are not needed
            // to keep it valid. Subscribing to none means apps stop sending accessibility
            // events at all; with TYPES_ALL_MASK system_server dispatched every event for
            // the whole lifetime of the connection (measured: system_server 29% -> 96%).
            if (Build.VERSION.SDK_INT >= 34) info.eventTypes = 0;
            ua.setServiceInfo(info);
        }
        return ua;
    }

    static void startWatchdog() {
        Thread t =
                new Thread(
                        () -> {
                            while (true) {
                                SystemClock.sleep(1000);
                                long now = SystemClock.uptimeMillis();
                                long started = dumpStarted;
                                if (started != 0 && now - started > DUMP_HANG_MS) System.exit(3);
                                if (started == 0 && now - lastRequest > IDLE_EXIT_MS)
                                    System.exit(0);
                            }
                        },
                        "waru-watchdog");
        t.setDaemon(true);
        t.start();
    }

    static AccessibilityNodeInfo activeRoot(UiAutomation ua) throws Exception {
        if (Build.VERSION.SDK_INT >= 33) {
            try {
                return (AccessibilityNodeInfo)
                        UiAutomation.class
                                .getMethod("getRootInActiveWindow", int.class)
                                .invoke(ua, PREFETCH_HYBRID);
            } catch (NoSuchMethodException e) {
                // Fall through to the public overload.
            }
        }
        return ua.getRootInActiveWindow();
    }

    /**
     * Root of the window the user is looking at. Right after connecting, or after the
     * app in front was restarted, the active window can be unknown for a moment
     * (uiautomator's QueryController retries for the same reason); then the focused
     * or largest application window from the window list is used.
     */
    static AccessibilityNodeInfo findRoot(UiAutomation ua) throws Exception {
        for (int attempt = 0; attempt < 6; attempt++) {
            AccessibilityNodeInfo root = activeRoot(ua);
            if (root != null) return root;
            AccessibilityNodeInfo best = null;
            long bestArea = -1;
            for (AccessibilityWindowInfo w : ua.getWindows()) {
                if (w.getType() != AccessibilityWindowInfo.TYPE_APPLICATION) continue;
                AccessibilityNodeInfo r = w.getRoot();
                if (r == null) continue;
                if (w.isActive() || w.isFocused()) return r;
                android.graphics.Rect b = new android.graphics.Rect();
                w.getBoundsInScreen(b);
                long area = (long) b.width() * b.height();
                if (area > bestArea) {
                    best = r;
                    bestArea = area;
                }
            }
            if (best != null) return best;
            SystemClock.sleep(250);
            if (Build.VERSION.SDK_INT >= 34) ua.clearCache();
        }
        return null;
    }

    static byte[] dump(UiAutomation ua, long idleMs) throws Exception {
        if (idleMs > 0) {
            try {
                ua.waitForIdle(idleMs, Math.min(idleMs * 4, 5_000));
            } catch (java.util.concurrent.TimeoutException ignored) {
                // Dump anyway: waru checks screen stability itself.
            }
        }
        if (Build.VERSION.SDK_INT >= 34) ua.clearCache();
        AccessibilityNodeInfo root = findRoot(ua);
        if (root == null) throw new IllegalStateException("null root node");
        Object global =
                Class.forName("android.hardware.display.DisplayManagerGlobal")
                        .getMethod("getInstance")
                        .invoke(null);
        Display display =
                (Display) global.getClass().getMethod("getRealDisplay", int.class).invoke(global, 0);
        Point size = new Point();
        display.getRealSize(size);
        ByteArrayOutputStream bytes = new ByteArrayOutputStream(256 * 1024);
        XmlSerializer xml = Xml.newSerializer();
        xml.setOutput(bytes, "UTF-8");
        xml.startDocument("UTF-8", true);
        xml.startTag("", "hierarchy");
        xml.attribute("", "rotation", Integer.toString(display.getRotation()));
        int[] count = {0};
        node(root, xml, 0, size.x, size.y, 0, count);
        xml.endTag("", "hierarchy");
        xml.endDocument();
        return bytes.toByteArray();
    }

    // Mirrors frameworks/base/cmds/uiautomator AccessibilityNodeInfoDumper.dumpNodeRec.
    static void node(
            AccessibilityNodeInfo n, XmlSerializer x, int index, int w, int h, int depth, int[] count)
            throws Exception {
        if (++count[0] > MAX_NODES || depth > MAX_DEPTH)
            throw new IllegalStateException("hierarchy too large");
        x.startTag("", "node");
        if (!nafExcluded(n) && !nafCheck(n)) x.attribute("", "NAF", "true");
        x.attribute("", "index", Integer.toString(index));
        x.attribute("", "text", safe(n.getText()));
        x.attribute("", "resource-id", safe(n.getViewIdResourceName()));
        x.attribute("", "class", safe(n.getClassName()));
        x.attribute("", "package", safe(n.getPackageName()));
        x.attribute("", "content-desc", safe(n.getContentDescription()));
        x.attribute("", "checkable", Boolean.toString(n.isCheckable()));
        x.attribute("", "checked", Boolean.toString(n.isChecked()));
        x.attribute("", "clickable", Boolean.toString(n.isClickable()));
        x.attribute("", "enabled", Boolean.toString(n.isEnabled()));
        x.attribute("", "focusable", Boolean.toString(n.isFocusable()));
        x.attribute("", "focused", Boolean.toString(n.isFocused()));
        x.attribute("", "scrollable", Boolean.toString(n.isScrollable()));
        x.attribute("", "long-clickable", Boolean.toString(n.isLongClickable()));
        x.attribute("", "password", Boolean.toString(n.isPassword()));
        x.attribute("", "selected", Boolean.toString(n.isSelected()));
        Rect r = new Rect();
        n.getBoundsInScreen(r);
        r.intersect(new Rect(0, 0, w, h));
        x.attribute("", "bounds", r.toShortString());
        x.attribute("", "drawing-order", Integer.toString(n.getDrawingOrder()));
        x.attribute("", "hint", safe(n.getHintText()));
        int children = n.getChildCount();
        for (int i = 0; i < children; i++) {
            AccessibilityNodeInfo child = n.getChild(i);
            if (child != null && child.isVisibleToUser()) node(child, x, i, w, h, depth + 1, count);
        }
        x.endTag("", "node");
    }

    static final String[] NAF_EXCLUDED = {
        "android.widget.GridView", "android.widget.GridLayout",
        "android.widget.ListView", "android.widget.TableLayout"
    };

    static boolean nafExcluded(AccessibilityNodeInfo n) {
        String cls = safe(n.getClassName());
        for (String c : NAF_EXCLUDED) if (cls.endsWith(c)) return true;
        return false;
    }

    static boolean nafCheck(AccessibilityNodeInfo n) {
        boolean naf =
                n.isClickable()
                        && n.isEnabled()
                        && safe(n.getContentDescription()).isEmpty()
                        && safe(n.getText()).isEmpty();
        return !naf || childNafCheck(n, 0);
    }

    static boolean childNafCheck(AccessibilityNodeInfo n, int depth) {
        if (depth > MAX_DEPTH) return false;
        int children = n.getChildCount();
        for (int i = 0; i < children; i++) {
            AccessibilityNodeInfo c = n.getChild(i);
            if (c == null) continue;
            if (!safe(c.getContentDescription()).isEmpty() || !safe(c.getText()).isEmpty())
                return true;
            if (childNafCheck(c, depth + 1)) return true;
        }
        return false;
    }

    static String safe(CharSequence s) {
        if (s == null) return "";
        StringBuilder b = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            char ch = s.charAt(i);
            boolean valid =
                    ch == 0x9 || ch == 0xA || ch == 0xD
                            || (ch >= 0x20 && ch <= 0xD7FF)
                            || (ch >= 0xE000 && ch <= 0xFFFD);
            b.append(valid ? ch : '.');
        }
        return b.toString();
    }

    static long parseLong(String s) {
        try {
            return Math.max(0, Math.min(Long.parseLong(s), 10_000));
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    static String describe(Throwable t) {
        while (t.getCause() != null) t = t.getCause();
        String m = t.getClass().getSimpleName() + ": " + t.getMessage();
        // RemoteExceptions carry the server's stack trace; keep only the message.
        int trace = m.indexOf("Remote stack trace");
        if (trace > 0) m = m.substring(0, trace).trim();
        m = m.replace('\n', ' ');
        return m.length() > 300 ? m.substring(0, 300) : m;
    }

    static void reply(OutputStream out, String s) throws java.io.IOException {
        out.write(s.getBytes(StandardCharsets.UTF_8));
        out.flush();
    }
}
