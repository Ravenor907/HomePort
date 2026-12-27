"""The PC's right-click menu: "Send to phone" on files in Dolphin, with the phone connected and without."""
import os, time
from kit import *
from files import make, got_ph, PHDIR
from touch import Finger

ODD = ["-rf two words.txt", "Zoë 50% #1 \"ok\" & 'more'.txt", "$(touch hacked);`touch hacked`.txt"]


def run(ph, pc, r):
    docs = pc.path("Menu"); os.makedirs(docs, exist_ok=True)
    def put(name, data):
        with open(f"{docs}/{name}", "wb") as f: f.write(data)
        return f"/home/practice/Menu/{name}"
    def dolphin():
        """Dolphin on that folder at a fixed place, so the first file is always at the same spot."""
        pc.close("dolphin"); pc.open("dolphin", "/home/practice/Menu"); w = until(lambda: pc.window("Dolphin"), 10)
        if not w: raise Stop("Dolphin didn't open")
        time.sleep(1.5); pc.place("Dolphin", 150, 120, 900, 640); time.sleep(1); return pc.window("Dolphin")
    def said(m): return pc.read("log/notes")[m:].decode("utf-8", "replace")       # the messages the PC showed since `m`
    def mark(): return len(pc.read("log/notes") or b"")
    def send(*paths, host="/hp/homeport"): return sh([pc.tool, "run", host, "send", *paths], 40)
    def menu_item(text, x, y, pic):
        """Holds the finger on a place (a right click) and reads the menu that opens: where `text` stands in it, or None."""
        finger.tap(x, y, 800); time.sleep(1.2); pc.shot(pic)
        return read_spot(pic, text)

    pc.open("bash", "-c", "exec dbus-monitor \"interface='org.freedesktop.Notifications',member='Notify'\" > ~/log/notes 2>/dev/null"); time.sleep(1)
    ph.sh(f"rm -rf {PHDIR}")
    # Touch mode, sideways: the finger reaches every place on the PC's screen
    ph.panel()
    if ph.seen("Trackpad", 1): ph.tap("Trackpad"); time.sleep(.5)
    ph.quiet(); ph.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1"); time.sleep(2.5); ph.w, ph.h = ph.h, ph.w; ph.quiet(); finger = Finger(ph, pc).learn()

    # ---- what the menu runs, with the phone connected
    photo = make(2_000_000, 11); p = put("photo.jpg", photo); c, out, err = send(p)
    r.check("Send to phone, connected: the file arrives unchanged", c == 0 and got_ph(ph, "photo.jpg", photo), (out + err).strip())
    odd = {n: make(3000 + i, i) for i, n in enumerate(ODD)}; c, out, err = send(*[put(n, d) for n, d in odd.items()]); lost = [n for n, d in odd.items() if not got_ph(ph, n, d, 12)]
    r.check("Three files with nasty names at once", c == 0 and not lost, f"missing: {lost} {(out + err).strip()}" if lost else "")
    r.check("... and nothing in a name is run as a command", not os.path.exists(f"{docs}/hacked") and not os.path.exists(pc.path("hacked")))
    os.makedirs(f"{docs}/A folder", exist_ok=True); m = mark(); c, out, err = send("/home/practice/Menu/A folder"); time.sleep(.5)
    r.check("A folder: it says that only files can be sent", c != 0 and "folder" in said(m).lower(), said(m)[-300:] or (out + err))
    m = mark(); c, out, err = send("/home/practice/Menu/gone.txt"); time.sleep(.5)
    r.check("A file that is gone: it says so", c != 0 and "gone.txt" in said(m), said(m)[-300:] or (out + err))

    # ---- the menu itself
    f = pc.read(".local/share/kio/servicemenus/homeport-send-to-phone.desktop") or b""
    r.check("The menu entry is where Dolphin looks for it, and Dolphin may run it", f and os.access(pc.path(".local/share/kio/servicemenus/homeport-send-to-phone.desktop"), os.X_OK))
    os.rmdir(f"{docs}/A folder"); [os.remove(f"{docs}/{n}") for n in os.listdir(docs)]; ph.sh(f"rm -rf {PHDIR}")
    menu = make(500_000, 12); put("from the menu.pdf", menu); dolphin(); place = menu_item("Send to phone", 367, 240, f"{ph.out}/menu.png")
    if r.check("Right click on a file: \"Send to phone\" is in the menu", place, "see menu.png"):
        finger.tap(*place); r.check("... and a click on it sends the file", got_ph(ph, "from the menu.pdf", menu, 15))
    ph.sh("input keyevent 111"); os.makedirs(f"{docs}/A folder"); os.remove(f"{docs}/from the menu.pdf"); dolphin()
    r.check("Right click on a folder: it isn't in the menu", menu_item("Send to phone", 367, 240, f"{ph.out}/menu-folder.png") is None, "see menu-folder.png"); ph.sh("input keyevent 111"); os.rmdir(f"{docs}/A folder"); pc.close("dolphin")

    # ---- the phone isn't connected
    ph.sh("settings put system user_rotation 0"); ph.w, ph.h = ph.h, ph.w; time.sleep(2)
    ph.end(); until(lambda: pc.ask("status").get("session") is None, 10); ph.sh("input keyevent KEYCODE_HOME"); ph.sh(f"am force-stop {PKG}")
    later = make(1_500_000, 13); m = mark(); c, out, err = send(put("later.pdf", later)); time.sleep(.8); s = said(m)
    r.check("Not connected: the PC says that it waits until Homeport is open on the phone", c == 0 and "later.pdf" in s and "open" in s.lower(), s[-400:] or (out + err))
    time.sleep(3); ph.open_app()
    r.check("... and it arrives when Homeport is opened, without a remote session", got_ph(ph, "later.pdf", later, 25) and pc.ask("status").get("session") is None)
    r.check("... and the phone says so", ph.says("later.pdf", 5) or "later.pdf" in ph.notes(), ph.texts()[:10])
    m = mark(); time.sleep(1); ph.sh("input keyevent KEYCODE_HOME"); ph.open_app(); time.sleep(4); r.check("Opening it again fetches nothing twice", ph.sh(f"ls {PHDIR}").count("later") == 1, ph.sh(f"ls {PHDIR}"))

    # ---- Homeport isn't running on the PC
    pc.stop_host(); time.sleep(1); m = mark(); c, out, err = send(put("no-host.txt", b"x")); time.sleep(.8)
    r.check("Homeport isn't running on the PC: it says so", c != 0 and "running" in said(m).lower(), said(m)[-300:] or (out + err)); pc.restart_host()
