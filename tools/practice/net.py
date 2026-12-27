"""Trouble on the line: slow, far away, losing packets, gone for a moment or for good, and from wifi to mobile data.
The test phone's own network is made worse (both directions); this PC's network isn't touched."""
import os, re, shutil, threading, time
from PIL import Image, ImageChops, ImageStat
from kit import *

TEXT = "The quick brown fox jumps over the lazy dog, 1234567890 times. Every letter must arrive, in this order."


class Line:
    """The phone's wifi, made worse on purpose."""
    def __init__(self, ph): self.ph = ph
    def su(self, *cmds): return self.ph.sh("su 0 sh -c '" + "; ".join(cmds) + "' 2>&1")
    def set(self, how):
        """`how`: what netem should do ("delay 60ms 10ms loss 1% rate 8mbit"), each way."""
        self.good()
        said = self.su("ip link add ifb9 type ifb", "ip link set ifb9 up", f"tc qdisc add dev ifb9 root netem limit 4000 {how}",
                       "tc filter add dev wlan0 ingress prio 100 protocol all matchall action mirred egress redirect dev ifb9", f"tc qdisc add dev wlan0 root netem limit 4000 {how}")
        if "netem" not in self.su("tc qdisc show dev wlan0") or "netem" not in self.su("tc qdisc show dev ifb9"): raise Stop("the bad line can't be made here: " + said[:200])
    def good(self): self.su("tc qdisc del dev wlan0 root", "tc filter del dev wlan0 ingress prio 100", "ip link del ifb9")
    def mobile(self, on): self.ph.sh(f"svc wifi {'disable' if on else 'enable'}")


def alike(ph, pc):
    """How different the phone's picture is from the PC's screen (0 = the same). Sideways, whole picture."""
    a, b = Image.open(ph.shot("net")).convert("L"), None; pc.shot(f"{ph.out}/net-pc.png"); b = Image.open(f"{ph.out}/net-pc.png").convert("L")
    W, H = a.size; w = min(W, H * 16 // 9); h = w * 9 // 16; a = a.crop(((W - w) // 2, (H - h) // 2, (W + w) // 2, (H + h) // 2)).resize((480, 270)); b = b.resize((480, 270))
    cut = (0, 20, 440, 270)   # without the phone's clock and the Controls handle
    return ImageStat.Stat(ImageChops.difference(a.crop(cut), b.crop(cut))).mean[0]


def run(ph, pc, r):
    line = Line(ph)
    def ended(): return next((t for t in ph.texts() if t.startswith("Disconnected")), "")
    def show(good, what, secs):
        """A window opens on the PC: how long until the phone shows it too?"""
        pc.close("kwrite"); time.sleep(1.5); pc.tidy(); pc.open("kwrite"); until(lambda: pc.window("KWrite"), 10); pc.place("KWrite", 500, 200, 900, 600); time.sleep(.8); t = time.time(); d = 99
        while time.time() - t < secs and d > good: d = alike(ph, pc)
        if not r.check(f"{what}: the phone shows what the PC shows", d <= good, f"after {time.time() - t:.0f} s, difference {d:.1f}, good is up to {good:.1f}"):
            for n in ("net.png", "net-pc.png"): shutil.copy(f"{ph.out}/{n}", f"{ph.out}/{what.split(' (')[0].replace(' ', '-').lower()}-{n}")
    def typing(what, secs):
        """Typed on the phone, read back letter by letter from a terminal on the PC."""
        f = "Stuff/net.txt"; pc.close("alacritty"); pc.run("bash", "-c", "mkdir -p ~/Stuff; : > ~/Stuff/net.txt")
        pc.open("alacritty", "-T", "typing-test", "-e", "bash", "-c", "stty -icanon; cat > ~/Stuff/net.txt"); until(lambda: pc.window("typing-test"), 10); time.sleep(2)
        if not ph.seen("Hide", 2): ph.card("Keyboard"); time.sleep(1)
        ph.sh("input text " + repr(TEXT.replace(" ", "%s"))); t = time.time(); got = lambda: (pc.read(f) or b"").decode("utf-8", "replace"); until(lambda: got() == TEXT, secs)
        r.check(f"{what}: every typed letter arrives, in order", got() == TEXT, f"{time.time() - t:.0f} s after the last key" if got() == TEXT else repr(got()[:120])); ph.quiet(); pc.close("alacritty")
    def tapped():
        m = pc.mark(); ph.touch(f"60:{ph.w * 3 // 10},{ph.h * 3 // 10}"); time.sleep(.4); return "code: 272, pressed: true" in pc.since(m)
    def smooth(what, least):
        """Something moves on the PC all the time: how many different pictures a second does the phone show? (Its screen is filmed.)"""
        pc.open("ffplay", "-loglevel", "quiet", "-window_title", "moving-test", "-f", "lavfi", "-i", "testsrc2=size=900x500:rate=60"); until(lambda: pc.window("moving-test"), 10); time.sleep(3); m = pc.mark()
        ph.sh("screenrecord --size 1560x720 --time-limit 6 /sdcard/moving.mp4", 20); again_started = pc.since(m).count("starting video"); film = f"{ph.out}/moving.mp4"; ph.adb("pull", "/sdcard/moving.mp4", film); ph.sh("rm /sdcard/moving.mp4"); pc.close("ffplay")
        n = re.findall(r"frame= *(\d+)", sh(["ffmpeg", "-hide_banner", "-i", film, "-vf", "mpdecimate", "-fps_mode", "passthrough", "-f", "null", "-"], 60)[2]); fps = int(n[-1]) / 6 if n else 0
        r.check(f"{what}: a moving picture moves smoothly", fps >= least, f"{fps:.0f} pictures a second, at least {least} wanted; the PC started its video anew {again_started} times in 6 s")
    def alive(what, secs=20):
        """Still (or again) connected, without a person doing anything: a tap arrives. Says how long that took."""
        t = time.time(); good = until(tapped, secs)
        if not good: ph.shot("net-dead-" + what.split(":")[0].replace(" ", "-").lower())
        return r.check(what, good, f"after {time.time() - t:.0f} s" if good else f"no tap arrived in {secs} s; the phone says: {ended() or 'nothing'}")
    def again():
        """Whatever happened: connected again for the next check."""
        for _ in range(12):
            if tapped(): return ph.quiet()
            if ended(): ph.tap("Try again")
            time.sleep(2)
        ph.sh(f"am force-stop {PKG}"); ph.connect(pc); ph.quiet()

    def moving(): return "MOVE:true" in pc.kwin("print('MOVE:' + workspace.windowList().some(w => w.move))")

    def lines():
        base = alike(ph, pc); good = base + 3; print(f"on a good line the two pictures differ by {base:.1f}")
        show(good, "Good line", 10); typing("Good line", 10); smooth("Good line", 20)
        for what, how, a, b in (("Far away (150 ms, some loss)", "delay 75ms 10ms loss 1% rate 20mbit", 10, 15),
                                ("Weak wifi (5% lost, 4 Mbit)", "delay 40ms 30ms loss 5% rate 4mbit", 15, 20),
                                ("One bar (1 Mbit, 3% lost)", "delay 100ms 40ms loss 3% rate 1mbit", 25, 30)):
            line.set(how); time.sleep(3); show(good, what, a); typing(what, b)
            if what.startswith("Far"): smooth(what, 12)
            line.good(); time.sleep(3)
            r.check(f"{what}: stays connected", not ended(), ended()); again()

    def drops():
        line.set("loss 100%"); time.sleep(3); line.good(); alive("No signal for 3 s: carries on by itself", 15); again()
        line.set("loss 100%"); t = time.time(); said = ""
        while time.time() - t < 9 and not said: said = next((x for x in ph.texts() if "connection" in x.lower() or "signal" in x.lower()), "")
        r.check("No signal: the phone says so within 9 s", bool(said), f"after {time.time() - t:.0f} s: {said}" if said else "it shows a frozen picture and says nothing"); ph.shot("net-no-signal")
        time.sleep(max(0, 25 - (time.time() - t))); line.good(); alive("No signal for 25 s: comes back by itself", 25); again()
        line.set("loss 100%"); time.sleep(60); print("after 60 s without signal:", ph.texts()[:6]); line.good(); alive("No signal for a minute: comes back by itself", 30); again()

    def gone():
        """No wifi and no mobile data, in the middle of typing: what the person sees, and that coming back lasts."""
        ph.sh("settings put system user_rotation 0"); ph.w, ph.h = ph.h, ph.w; time.sleep(2.5)
        if not ph.seen("Hide", 2): ph.card("Keyboard"); time.sleep(1)
        ph.chip("Ctrl"); m = ph.logmark(); ph.sh("svc data disable"); line.set("loss 100%")
        r.check("No internet at all: the phone says that it reconnects", until(lambda: ph.seen("Connection lost. Reconnecting to", part=True), 60), ph.texts()[:6]); ph.shot("net-reconnecting"); time.sleep(12)
        line.good(); t = time.time(); back = until(lambda: ph.seen("Controls") and not ph.seen("Connection lost", part=True), 40); r.check("... comes back by itself", back, f"after {time.time() - t:.0f} s")
        time.sleep(35); r.check("... and stays (no old try gets through late and throws it out)", ph.seen("Controls") and not ended(), ended() or [l[24:] for l in ph.applog(m) if "phase=" in l][-3:])
        x = pc.mark(); until(lambda: ph.seen("Controls"), 5); ph.card("Keyboard"); time.sleep(1); ph.sh("input text a"); time.sleep(.6); t = pc.since(x); r.check("... and Ctrl isn't still held", 'Text { text: "a" }' in t and "code: 29, pressed: true" not in t, t[-200:]); ph.quiet()
        ph.sh("svc data enable; settings put system user_rotation 1"); ph.w, ph.h = ph.h, ph.w; time.sleep(2.5)

    def drag():
        # Touch mode, so the finger is on the title bar at once; the line goes while it holds the window.
        pc.close("kwrite"); pc.tidy(); pc.open("kwrite"); until(lambda: pc.window("KWrite"), 10); time.sleep(1); pc.place("KWrite", 500, 300, 700, 400); time.sleep(1); ph.quiet(); ph.panel()
        if ph.seen("Trackpad", 1): ph.tap("Trackpad"); time.sleep(.5)
        ph.quiet(); pw = min(ph.w, ph.h * 16 // 9); k = pw / 1920; ox, oy = (ph.w - pw) // 2, (ph.h - pw * 9 // 16) // 2; w = until(lambda: pc.window("KWrite"), 8)
        if not w: raise Stop(f"no KWrite window to drag: {pc.windows()}")
        x, y = round(ox + (w["x"] + 250) * k), round(oy + (w["y"] + 14) * k)
        m = pc.mark(); t = threading.Thread(target=lambda: ph.touch(f"5000:{x},{y}>{x + 1000},{y + 200}")); t.start(); held = until(moving, 5, .2); line.set("loss 100%"); s = time.time(); t.join()
        still = moving(); free = until(lambda: not moving(), 60, 1)
        r.check("Signal lost while dragging a window: the PC lets go of it", held and still and free, f"{time.time() - s:.0f} s after the line went" if held and still else f"the test didn't hold the window ({held}, {still})")
        line.good(); alive("Then it carries on by itself", 30); again(); ph.panel()
        if ph.seen("Touch", 1): ph.tap("Touch")
        ph.quiet()

    def move():
        line.mobile(True); alive("From wifi to mobile data: carries on by itself", 25); again()
        line.mobile(False); time.sleep(6); alive("Back to wifi: carries on by itself", 25); again()
        ph.sh("cmd connectivity airplane-mode enable"); time.sleep(4); ph.sh("cmd connectivity airplane-mode disable"); alive("Airplane mode on and off: comes back by itself", 40); again()

    ph.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1"); time.sleep(2.5); ph.w, ph.h = ph.h, ph.w
    try:
        ph.quiet(); time.sleep(1)
        for part in os.environ.get("NET", "lines drops gone drag move").split(): locals()[part]()     # NET=drag: only that
    finally:
        line.good(); line.mobile(False); ph.sh("svc data enable; cmd connectivity airplane-mode disable"); ph.sh("settings put system user_rotation 0"); ph.w, ph.h = ph.h, ph.w; time.sleep(2)
