"""The device that has the file sends it. From the phone, on the PC: open Homeport's own window, "Send files…", choose, and it's in the phone's Downloads.
And the other way: "Send files" on the phone app's home page, without connecting."""
import os, time
from kit import *
from files import make, got_ph, got_pc, ph_put, pick_on_phone, PHDIR
from touch import Finger


def run(ph, pc, r):
    docs = pc.path("Documents"); os.makedirs(docs, exist_ok=True); ph.sh(f"rm -rf {PHDIR}")
    report, holiday = make(900_000, 21), make(4_000_000, 22)
    for n, d in (("Report.pdf", report), ("Holiday.jpg", holiday)):
        with open(f"{docs}/{n}", "wb") as f: f.write(d)
    ph.panel()
    if ph.seen("Trackpad", 1): ph.tap("Trackpad"); time.sleep(.5)      # touch mode: the finger is the mouse
    ph.quiet()

    def spot(text, pic):
        """Where a word stands on the PC's screen right now."""
        pc.shot(f"{ph.out}/{pic}.png"); return read_spot(f"{ph.out}/{pic}.png", text)

    def send(way, name, data):
        finger = Finger(ph, pc).learn(); l, t, rr, b = finger.seen()
        pc.close("homeport-app"); pc.open("env", "LD_LIBRARY_PATH=/hp/lib", "/hp/homeport-app")
        if not until(lambda: pc.window("Homeport"), 10): raise Stop("Homeport's window didn't open on the PC")
        time.sleep(2); pc.place("Homeport", l + 5, t + 40, min(900, rr - l - 10), min(760, b - t - 60)); time.sleep(1.2); ph.shot(f"window-{way}")
        s = spot("Send files…", f"window-{way}-pc")
        if not r.check(f"{way} file: the PC app's first page has \"Send files…\"", s and l < s[0] < rr and t < s[1] < b, f"{s}, in view {l},{t} to {rr},{b}"): return
        finger.tap(*s); opened = until(lambda: pc.window("Send to your phone"), 8); time.sleep(1.5); ph.shot(f"picker-{way}")
        if not r.check(f"{way} file: a tap on it opens the PC's file window", opened, pc.windows()): return
        r.check(f"{way} file: no phone keyboard over the list of files", ph.find("Hide") is None, ph.texts()[:8])
        g = pc.window("Send to your phone")
        r.check(f"{way} file: the file window fits on the phone's screen", g["x"] >= l - 5 and g["x"] + g["w"] <= rr + 5 and g["y"] >= t - 5 and g["y"] + g["h"] <= b + 5, f"window {round(g['x'])},{round(g['y'])} {round(g['w'])}x{round(g['h'])}, in view {l},{t} to {rr},{b}")
        for step in ("Documents", name):
            s = spot(step, f"picker-{way}-{step}")
            if not r.check(f"{way} file: \"{step}\" can be seen in it", s): return
            finger.double(*s) if step == "Documents" else finger.tap(*s); time.sleep(1.2)   # KDE opens a folder with a double click
        before = got_ph(ph, name, data, 1)
        finger.tap(g["x"] + g["w"] - 138, g["y"] + g["h"] - 23)      # the Send button, bottom right (the window's title says "Send" too)
        r.check(f"{way} file: a tap on Send and the file is in the phone's Downloads, unchanged", not before and got_ph(ph, name, data, 15), ph.sh(f"ls {PHDIR}"))
        pc.close("homeport-app")

    # Sideways, as a person holds the phone to choose something on the PC's screen: upright only a part of the file window is in view.
    # A tablet lies sideways to begin with.
    def turn(way): ph.sh(f"settings put system user_rotation {way}"); time.sleep(2.5); ph.w, ph.h = ph.h, ph.w
    upright = ph.h > ph.w
    if upright: turn(1); ph.quiet()
    try:
        send("One", "Report.pdf", report)
        send("Another", "Holiday.jpg", holiday)
    finally:
        if upright: turn(0)
        ph.panel()
        if ph.seen("Touch", 1): ph.tap("Touch")      # back to the trackpad, for the next part
        ph.quiet()

    # ---- the other way, from the phone app's home page
    ph.end(); until(lambda: pc.ask("status").get("session") is None, 10)
    photo = make(2_500_000, 23); ph_put(ph, "from home.jpg", photo); ph.open_app()
    if not r.check("Phone app, home page: \"Send files\" under the PC", ph.seen("Send files", 12), ph.texts()[:12]): return
    ph.shot("home"); ph.tap("Send files")
    if ph.seen("Allow", 3): ph.tap("Allow")
    pick_on_phone(ph, ["from home.jpg"])
    said = ph.says("Sent from home.jpg", 12)
    r.check("... choose one, and it is in the PC's Downloads, unchanged", got_pc(pc, "from home.jpg", photo, 15), said)
    r.check("... the phone says so, and no remote session was needed", said and pc.ask("status").get("session") is None, said)
    ph.connect(pc)
