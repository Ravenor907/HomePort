import android.content.ClipData;
import android.content.ClipDescription;
import android.os.IBinder;
import android.os.PersistableBundle;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.Base64;

/**
 * Reads or sets a test phone's clipboard from the PC, as a person copying in another app would:
 *   CLASSPATH=/data/local/tmp/phone.dex app_process / PhoneClip get | set BASE64 | setfile PATH
 * Text goes as base64 (long text: in a file) so emoji and line breaks survive the shell. For test phones only.
 */
public class PhoneClip {
    public static void main(String[] a) throws Exception {
        Object svc = Class.forName("android.content.IClipboard$Stub").getMethod("asInterface", IBinder.class).invoke(null,
            (IBinder) Class.forName("android.os.ServiceManager").getMethod("getService", String.class).invoke(null, "clipboard"));
        if (a[0].startsWith("set")) {
            byte[] text = a[0].equals("set") ? Base64.getDecoder().decode(a[1]) : java.nio.file.Files.readAllBytes(java.nio.file.Paths.get(a[1]));
            ClipData clip = ClipData.newPlainText("test", new String(text, StandardCharsets.UTF_8));
            PersistableBundle quiet = new PersistableBundle();   // no "Copied" bubble over the screen
            quiet.putBoolean("com.android.systemui.SUPPRESS_CLIPBOARD_OVERLAY", true);
            clip.getDescription().setExtras(quiet);
            call(svc, "setPrimaryClip", clip);
        } else {
            ClipData clip = (ClipData) call(svc, "getPrimaryClip", null);
            CharSequence t = clip == null || clip.getItemCount() == 0 ? null : clip.getItemAt(0).getText();
            System.out.println("clip:" + (t == null ? "" : Base64.getEncoder().encodeToString(t.toString().getBytes(StandardCharsets.UTF_8))));
        }
    }

    /** The service's arguments differ per Android version: package name first, then nulls and zeroes. */
    static Object call(Object svc, String name, ClipData clip) throws Exception {
        for (Method m : svc.getClass().getMethods()) {
            if (!m.getName().equals(name)) continue;
            Class<?>[] t = m.getParameterTypes();
            Object[] v = new Object[t.length];
            boolean pkg = false;
            for (int i = 0; i < t.length; i++) {
                if (t[i] == ClipData.class) v[i] = clip;
                else if (t[i] == String.class && !pkg) { v[i] = "com.android.shell"; pkg = true; }
                else if (t[i] == int.class) v[i] = 0;
            }
            return m.invoke(svc, v);
        }
        throw new IllegalStateException("no " + name);
    }
}
