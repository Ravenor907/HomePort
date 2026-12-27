"""Touch mode: the finger goes straight to the thing on the picture. Tap, double tap, hold, drag, scroll, upright and sideways."""
import os, time
from kit import *


class Finger:
    """Finds the place on the phone's screen for a place on the PC's screen: two taps on the empty desktop tell how they match."""
    def __init__(self, ph, pc): self.ph, self.pc = ph, pc
    def learn(self):
        at = []
        for fx, fy in ((.3, .35), (.7, .6)):
            x, y = int(self.ph.w * fx), int(self.ph.h * fy); self.ph.touch(f"60:{x},{y}"); time.sleep(.5); at.append((x, y, *self.pc.pointer()))
        (a, b, pa, pb), (c, d, pc_, pd) = at
        if pa == pc_ or pb == pd: raise Stop(f"the pointer doesn't follow the finger: {at}")
        self.kx, self.ky = (c - a) / (pc_ - pa), (d - b) / (pd - pb); self.ox, self.oy = a - pa * self.kx, b - pb * self.ky
        return self
    def at(self, x, y): return round(self.ox + x * self.kx), round(self.oy + y * self.ky)
    def seen(self):
        """The part of the PC's screen that is in view: left, top, right, bottom in PC pixels."""
        return [round(v) for v in (max(0, -self.ox / self.kx), max(0, -self.oy / self.ky), min(1920, (self.ph.w - self.ox) / self.kx), min(1080, (self.ph.h - self.oy) / self.ky))]
    def tap(self, x, y, ms=70): a, b = self.at(x, y); self.ph.touch(f"{ms}:{a},{b}")
    def double(self, x, y, gap=110, slip=12): a, b = self.at(x, y); self.ph.touch(f"70:{a},{b}", f"w{gap}", f"70:{a + slip},{b - slip}")
    def drag(self, x, y, tx, ty, ms=900): (a, b), (c, d) = self.at(x, y), self.at(tx, ty); self.ph.touch(f"{ms}:{a},{b}>{c},{d}")


def clicks(pc, m, code=272): return pc.since(m).count(f"Button {{ code: {code}, pressed: true }}")


def one_way(ph, pc, r, way):
    pc.close("dolphin"); pc.close("kwrite"); pc.tidy(); time.sleep(1); f = Finger(ph, pc).learn(); l, t, rr, b = f.seen(); print(way, "in view:", f.seen(), f"one PC pixel is {f.kx:.2f} phone pixels")
    # a place in view that is only desktop
    x, y = l + (rr - l) * .5, t + (b - t) * .45
    for ms, what in ((60, "a very short tap"), (150, "a normal tap"), (260, "a slow tap"), (350, "a very slow tap")):
        m = pc.mark(); f.tap(x, y, ms); time.sleep(.7); n = clicks(pc, m); right = clicks(pc, m, 273)
        r.check(f"{way}: {what} ({ms} ms) is one click", n == 1 and not right, f"{n} clicks, {right} right clicks")
    m = pc.mark(); f.tap(x, y, 800); time.sleep(.7); r.check(f"{way}: holding is one right click", clicks(pc, m, 273) == 1 and not clicks(pc, m), f"{clicks(pc, m)} clicks, {clicks(pc, m, 273)} right clicks"); ph.sh("input keyevent 111"); time.sleep(.4)

    # a window that fits in the part in view
    w, h = min(620, rr - l - 20), min(420, b - t - 160); wx, wy = l + 10, t + 60
    pc.run("bash", "-c", "mkdir -p ~/Drag/Target; rm -f ~/Drag/Target/*; echo hi > ~/Drag/move-me.txt; mkdir -p ~/Stuff; for i in $(seq 400); do echo \"Line $i of a long page\"; done > ~/Stuff/long.txt")
    pc.open("kwrite", "/home/practice/Stuff/long.txt"); until(lambda: pc.window("long"), 8); time.sleep(1.5); pc.place("long", wx, wy, w, h); time.sleep(.8); ph.quiet(); v = pc.window("long")
    f.drag(v["x"] + v["w"] * .3, v["y"] + 14, v["x"] + v["w"] * .3 + 60, v["y"] + 14 + 70); time.sleep(.8); n = pc.window("long"); d = (round(n["x"] - v["x"]), round(n["y"] - v["y"]))
    r.check(f"{way}: a window follows the finger by its title bar", abs(d[0] - 60) < 15 and abs(d[1] - 70) < 15 and n["w"] == v["w"], f"wanted 60, 70, moved {d}")
    pc.place("long", wx, wy, w, h); time.sleep(.6); v = pc.window("long")
    pc.shot(f"{ph.out}/a.png"); (cx, low), (_, high) = f.at(v["x"] + v["w"] / 2, v["y"] + v["h"] * .85), f.at(0, v["y"] + v["h"] * .25)   # both ends inside the window
    for _ in range(3): ph.touch(f"300:{cx - 130},{low}>{cx - 130},{high}+{cx + 130},{low}>{cx + 130},{high}"); time.sleep(.3)
    time.sleep(.6); pc.shot(f"{ph.out}/b.png"); n = pc.changed(f"{ph.out}/a.png", f"{ph.out}/b.png", v); r.check(f"{way}: two fingers scroll the page", n > .02, f"{n:.1%} of it looks different")
    v = pc.window("long"); f.tap(v["x"] + v["w"] - 15, v["y"] + 14); r.check(f"{way}: a tap on the small X closes the window", until(lambda: not pc.window("long"), 4), f"the X is {24 * abs(f.kx):.0f} phone pixels wide")

    pc.close("kwrite"); pc.open("dolphin", "/home/practice"); until(lambda: pc.window("Dolphin"), 10); time.sleep(1.5); pc.place("Dolphin", wx, wy, w, h); time.sleep(1); ph.quiet(); pc.shot(f"{ph.out}/dolphin-{way}.png")
    pc.close("dolphin")


def run(ph, pc, r):
    ph.panel()
    if ph.seen("Trackpad", 1): ph.tap("Trackpad"); time.sleep(.5)     # the button shows the way that is on, a tap changes it
    r.check("Touch mode is on", ph.seen("Touch", 2)); ph.quiet()
    one_way(ph, pc, r, "Upright")
    ph.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1"); time.sleep(2.5); ph.w, ph.h = ph.h, ph.w
    try: ph.quiet(); one_way(ph, pc, r, "Sideways")
    finally:
        ph.sh("settings put system user_rotation 0"); ph.w, ph.h = ph.h, ph.w; time.sleep(2)
        ph.panel()
        if ph.seen("Touch", 1): ph.tap("Touch")
        ph.quiet()
