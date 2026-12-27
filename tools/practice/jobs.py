"""Everyday jobs on the practice PC, done with fingers on the test phone, and counted: did it work, how many touches,
how much finger time. A simple stand-in for a person: it looks where the pointer is, slides, corrects, taps."""
import json, os, time
from kit import *


class Hand:
    """Moves the PC's pointer with one-finger slides and counts what that takes."""
    def __init__(self, ph, pc): self.ph, self.pc, self.touches, self.secs = ph, pc, 0, 0.0
    def reset(self): self.touches, self.secs = 0, 0.0

    def do(self, *steps):
        self.ph.touch(*steps)
        t = [s for s in steps if not s.startswith("w")]
        self.touches += len(t); self.secs += sum(int(s.split(":")[0]) for s in t) / 1000 + 0.25 * len(t)   # 0.25 s to aim each touch

    def spot(self):
        """A comfortable place for the finger: the middle of the free part of the screen."""
        hide = self.ph.find("Hide")      # the key row above the keyboard, which may have opened by itself
        bottom = self.ph.box(hide)[1] - 60 if hide is not None else self.ph.h
        self.room = bottom * .75
        return self.ph.w // 2, int(bottom * .52)

    def to(self, x, y, near=6, tries=14):
        """Pointer to a place on the PC's screen, within `near` PC pixels."""
        cx, cy = self.spot()
        for _ in range(tries):
            p = self.pc.pointer()
            if not p: return False
            dx, dy = x - p[0], y - p[1]; far = max(abs(dx), abs(dy))
            if far <= near: return True
            gain, ms = (0.6, 380) if far > 250 else (0.38, 420) if far > 60 else (0.26, 450)   # fast far away, slow close by
            fx, fy = dx / gain, dy / gain; k = min(1, 1000 / max(abs(fx), 1), min(900, self.room) / max(abs(fy), 1)); fx, fy = fx * k, fy * k
            m = max(abs(fx), abs(fy))
            if m < 26: fx, fy = fx * 26 / m, fy * 26 / m      # shorter slides count as a tap
            self.do(f"{ms}:{cx - fx / 2:.0f},{cy - fy / 2:.0f}>{cx + fx / 2:.0f},{cy + fy / 2:.0f}"); time.sleep(0.25)
        return False

    def tap(self): x, y = self.spot(); self.do(f"50:{x},{y}"); time.sleep(0.4)
    def double(self): x, y = self.spot(); self.do(f"50:{x},{y}", "w90", f"50:{x},{y}"); time.sleep(0.5)
    def right(self): x, y = self.spot(); self.do(f"60:{x - 130},{y}+{x + 130},{y}"); time.sleep(0.6)
    def drag(self, dx, dy):
        """Tap, then touch again on the same spot, hold and slide by about this many PC pixels. A second touch far from the tap is no drag for the app."""
        x, y = self.spot(); g = 0.38; self.do(f"50:{x},{y}", "w90", f"900:{x},{y}>{x + dx / g:.0f},{y + dy / g:.0f}"); time.sleep(0.5)
    def scroll(self, dy, times=1):
        x, y = self.spot()
        for _ in range(times): self.do(f"300:{x - 130},{y + dy / 2:.0f}>{x - 130},{y - dy / 2:.0f}+{x + 130},{y + dy / 2:.0f}>{x + 130},{y - dy / 2:.0f}"); time.sleep(0.3)


def run(ph, pc, r):
    hand = Hand(ph, pc); score = []
    pc.run("bash", "-c", "mkdir -p ~/Stuff/Target; for i in $(seq 400); do echo \"Line $i of a long page\"; done > ~/Stuff/long.txt; echo hi > ~/Stuff/move-me.txt")

    def job(name, fn):
        hand.reset(); n0 = len(ph.taps)
        try: good, note = fn()
        except Stop as e: good, note = False, str(e)[:160]
        extra = len(ph.taps) - n0; touches = hand.touches + extra; secs = hand.secs + extra * 0.9   # a labelled button: about a second to find and hit
        ph.shot("job-" + name.split(":")[0].replace(" ", "-").lower()); pc.shot(f"{ph.out}/job-{name.split(':')[0].replace(' ', '-').lower()}-pc.png")
        score.append({"job": name, "ok": bool(good), "touches": touches, "secs": round(secs), "note": str(note)})
        r.check(name, good, f"{touches} touches, about {secs:.0f} s{'; ' + str(note) if note else ''}")
        ph.quiet()

    def close_small_x():
        pc.close("kwrite"); time.sleep(0.5)   # the one from before would lie right under it and look like "still open"
        pc.open("kwrite"); until(lambda: pc.window("KWrite"), 8); time.sleep(1.5); pc.place("KWrite", 260, 180, 700, 480); time.sleep(1)
        w = pc.window("KWrite")
        if not hand.to(w["x"] + w["w"] - 15, w["y"] + 14, 7): return False, f"pointer at {pc.pointer()}"
        hand.tap(); return until(lambda: not pc.window("KWrite"), 4), "a 24-pixel button, 1 screen width away"

    def start_program():
        ph.card("More"); ph.tap("App menu"); time.sleep(1.5); m = ph.seen("Hide", 2)
        if not m: ph.card("Keyboard"); time.sleep(1)
        ph.sh("input text kwrite"); time.sleep(1.5); ph.sh("input keyevent 66"); ok = until(lambda: pc.window("KWrite"), 8)
        return ok, "" if m else "the keyboard had to be opened by hand"

    def ctrl_s():
        f = "Stuff/typed.txt"; open(pc.path(f), "w").close(); pc.close("kwrite"); pc.tidy(); pc.open("kwrite", f"/home/practice/{f}"); until(lambda: pc.window("typed"), 8); time.sleep(2)
        if not ph.seen("Hide", 2): ph.card("Keyboard"); time.sleep(1)
        text = "Hi! I will be home at 7:30, can you start dinner? Thanks (really)."
        ph.sh("input text " + repr(text.replace(" ", "%s"))); time.sleep(1); ph.ctrl("s"); ok = until(lambda: (pc.read(f) or b"").decode().strip() == text, 5)
        return ok, "" if ok else repr((pc.read(f) or b"").decode()[:80])

    def undo():
        ph.ctrl("z"); ph.ctrl("z"); ph.ctrl("s"); time.sleep(1); left = (pc.read("Stuff/typed.txt") or b"").decode().strip(); return left != "Hi! I will be home at 7:30, can you start dinner? Thanks (really).", repr(left[:50])  # twice: the first step back is only the line end that KWrite adds when it saves

    def move_window():
        pc.place("typed", 200, 160, 640, 420); time.sleep(0.6); w = pc.window("typed")
        if not hand.to(w["x"] + 220, w["y"] + 14, 9): return False, "couldn't reach the title bar"
        hand.drag(180, 120); time.sleep(0.6); v = pc.window("typed"); d = (v["x"] - w["x"], v["y"] - w["y"])
        return d[0] > 60 and d[1] > 40, f"moved by {d[0]:.0f}, {d[1]:.0f}"

    def move_file():
        pc.run("bash", "-c", "mkdir -p ~/Drag/Target; rm -f ~/Drag/Target/*; echo hi > ~/Drag/move-me.txt"); f = pc.path("Drag/Target/move-me.txt")
        pc.close("dolphin"); pc.open("dolphin", "/home/practice/Drag"); until(lambda: pc.window("Dolphin"), 10); time.sleep(1.5); pc.place("Dolphin", 150, 120, 900, 560); time.sleep(0.8)
        # where the two icons stand in a Dolphin of this size at this place (read from a picture)
        if not hand.to(505, 240, 12): return False, "couldn't reach the file"
        hand.drag(367 - 505, 0); time.sleep(1); p = pc.pointer()
        # KDE asks what to do in a menu that opens right at the pointer; "Move Here" is its first line
        if hand.to(p[0] + 75, p[1] + 17, 7): hand.tap()
        time.sleep(0.8); there = os.path.exists(f); pc.close("dolphin")
        return there, "" if there else f"open windows: {pc.windows()}"

    def switch_window():
        pc.open("dolphin", "/home/practice/Stuff"); until(lambda: pc.window("Dolphin"), 10); time.sleep(1.5)
        ph.card("More"); ph.tap("Switch window"); time.sleep(1)
        w = pc.window("typed"); return w and w["active"], ""

    def dolphin(x=150, y=120):
        if not pc.window("Dolphin"): pc.open("dolphin", "/home/practice/Stuff"); until(lambda: pc.window("Dolphin"), 10)
        pc.place("Dolphin", x, y, 900, 560); time.sleep(0.8); return pc.window("Dolphin")

    def right_click():
        w = dolphin(); 
        if not hand.to(w["x"] + 620, w["y"] + 420, 25): return False, "couldn't get there"
        n = len(pc.kwin("for (const w of workspace.windowList()) print('W')")); hand.right(); time.sleep(0.6)
        m = len(pc.kwin("for (const w of workspace.windowList()) print('W')")); ph.sh("input keyevent 111"); return m > n, "the menu opened" if m > n else "no menu"

    def scroll_page():
        pc.close("kwrite"); pc.tidy(); pc.open("kwrite", "/home/practice/Stuff/long.txt"); until(lambda: pc.window("long"), 8); pc.place("long", 200, 120, 900, 700); time.sleep(1.2)
        w = pc.window("long"); hand.to(w["x"] + 300, w["y"] + 350, 60); pc.shot(f"{ph.out}/a.png"); hand.scroll(900, 4); time.sleep(0.8); pc.shot(f"{ph.out}/b.png")
        n = pc.changed(f"{ph.out}/a.png", f"{ph.out}/b.png", w); return n > .02, f"four two-finger slides, {n:.1%} of the page looks different"

    def select_copy():
        f = "Stuff/sel.txt"
        with open(pc.path(f), "w") as x: x.write("PleaseCopyThisWord\n" * 30)
        pc.close("kwrite"); pc.tidy(); pc.open("kwrite", f"/home/practice/{f}"); until(lambda: pc.window("sel"), 8); pc.place("sel", 200, 120, 800, 600); time.sleep(1.2); w = pc.window("sel")
        ph.set_clip("old"); hand.to(w["x"] + 110, w["y"] + 260, 12); hand.double(); ph.card("Copy")
        ok = until(lambda: ph.clip() == "PleaseCopyThisWord", 5); return ok, repr(ph.clip()[:40])

    def early_tap():
        """The keyboard opens by itself just as the finger comes down for something else: the keys that pop up under it must not take that tap."""
        w = pc.window("sel"); ph.quiet(); hand.to(w["x"] + 110, w["y"] + 260, 12); hand.tap()
        if not ph.seen("Tab", 6): return False, "the keyboard didn't open by itself"
        x1, y1, x2, y2 = ph.still("Tab"); ph.quiet(); time.sleep(1); x, y = hand.spot(); m = pc.mark()
        hand.do(f"50:{x},{y}", "w1000", f"50:{min(x1 + 30, ph.w - 20)},{(y1 + y2) // 2}"); time.sleep(1); t = pc.since(m)
        return "code: 15, pressed: true" not in t and ph.seen("Hide", 2), "Tab was pressed" if "code: 15, pressed: true" in t else ""

    def close_window():
        ph.card("More"); ph.tap("Close window"); return until(lambda: not pc.window("sel"), 5), ""

    def sound():
        m = pc.mark(); pc.run("bash", "-c", "f=/usr/share/sounds/ocean/stereo/complete-media-burn.oga; [ -e $f ] || f=$(find /usr/share/sounds -name '*.oga' | head -1); timeout 6 pw-play $f")
        s = "sending the PC's sound" in open(f"{HOME}/log/homeport").read(); mute = "Mute: yes" in pc.run("pactl", "get-sink-mute", "@DEFAULT_SINK@")
        return s and mute, "sound goes to the phone, the PC itself is quiet" if mute else "the PC's speakers weren't muted"

    for name, fn in (("Start a program: app menu, type its name, Enter", start_program), ("Close a window with its small X", close_small_x),
                     ("Type a message and save it: Ctrl+S", ctrl_s), ("Undo: Ctrl+Z", undo), ("Move a window by its title bar", move_window), ("Drag a file into a folder", move_file),
                     ("Switch between two windows", switch_window), ("Right click: the menu opens", right_click),
                     ("Scroll a long page", scroll_page), ("Select a word and copy it to the phone", select_copy),
                     ("A tap just as the keyboard opens by itself presses no key", early_tap), ("Close a window from the menu", close_window), ("Hear the PC, and the PC is quiet", sound)):
        job(name, fn)
    with open(f"{ph.out}/jobs.json", "w") as f: json.dump(score, f, indent=1)
