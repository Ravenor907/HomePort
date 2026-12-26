import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.MotionEvent;
import android.view.MotionEvent.PointerCoords;
import android.view.MotionEvent.PointerProperties;
import java.lang.reflect.Method;

/**
 * Real finger gestures on a test phone, also with several fingers (adb's own "input" has only one):
 *   CLASSPATH=/data/local/tmp/phone.dex app_process / PhoneTouch STEP...
 * Each STEP is one touch: MS:X1,Y1>X2,Y2[+X1,Y1>X2,Y2...] moves the fingers for MS milliseconds, then lifts them.
 *   "60:500,900" a tap    "250:500,900>500,300" a slide    "60:400,900+600,900" a tap with two fingers
 * w200 waits 200 ms between touches. A path may have more points: 400:1,1>2,2>3,3. For test phones only.
 */
public class PhoneTouch {
    static Object im;
    static Method inject;

    public static void main(String[] a) throws Exception {
        Class<?> c = Class.forName("android.hardware.input.InputManagerGlobal");
        im = c.getMethod("getInstance").invoke(null);
        inject = c.getMethod("injectInputEvent", InputEvent.class, int.class);
        for (String step : a) {
            if (step.startsWith("w")) { Thread.sleep(Long.parseLong(step.substring(1))); continue; }
            String[] p = step.split(":");
            String[] fingers = p[1].split("\\+");
            float[][][] path = new float[fingers.length][][];
            for (int i = 0; i < fingers.length; i++) {
                String[] pts = fingers[i].split(">");
                path[i] = new float[pts.length][];
                for (int k = 0; k < pts.length; k++) {
                    String[] xy = pts[k].split(",");
                    path[i][k] = new float[] { Float.parseFloat(xy[0]), Float.parseFloat(xy[1]) };
                }
            }
            touch(Long.parseLong(p[0]), path);
        }
    }

    static void touch(long ms, float[][][] path) throws Exception {
        int n = path.length;
        long t0 = SystemClock.uptimeMillis();
        send(t0, MotionEvent.ACTION_DOWN, 1, path, 0);
        for (int i = 1; i < n; i++) send(t0, MotionEvent.ACTION_POINTER_DOWN | (i << 8), i + 1, path, 0);
        for (long t = 8; t < ms; t = SystemClock.uptimeMillis() - t0 + 8) {   // about 120 a second, like the S25's screen
            Thread.sleep(8);
            if (path[0].length > 1) send(t0, MotionEvent.ACTION_MOVE, n, path, Math.min(1f, (float) t / ms));
        }
        if (path[0].length > 1) send(t0, MotionEvent.ACTION_MOVE, n, path, 1);
        for (int i = n - 1; i > 0; i--) send(t0, MotionEvent.ACTION_POINTER_UP | (i << 8), i + 1, path, 1);
        send(t0, MotionEvent.ACTION_UP, 1, path, 1);
    }

    static void send(long t0, int action, int count, float[][][] path, float at) throws Exception {
        PointerProperties[] props = new PointerProperties[count];
        PointerCoords[] c = new PointerCoords[count];
        for (int i = 0; i < count; i++) {
            props[i] = new PointerProperties();
            props[i].id = i;
            props[i].toolType = MotionEvent.TOOL_TYPE_FINGER;
            c[i] = new PointerCoords();
            float where = at * (path[i].length - 1);
            int k = Math.min((int) where, Math.max(0, path[i].length - 2));
            float[] p = path[i][k], q = path[i][Math.min(k + 1, path[i].length - 1)];
            c[i].x = p[0] + (q[0] - p[0]) * (where - k);
            c[i].y = p[1] + (q[1] - p[1]) * (where - k);
            c[i].pressure = 1;
            c[i].size = 0.1f;
        }
        MotionEvent e = MotionEvent.obtain(t0, SystemClock.uptimeMillis(), action, count, props, c, 0, 0, 1, 1, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0);
        inject.invoke(im, e, 2);   // 2: wait until the app has handled it
        e.recycle();
    }
}
