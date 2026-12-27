"""What the real-use tests share: a test phone driven over adb, and the practice PC (tools/practice-pc.sh)."""
import base64, csv, hashlib, io, json, os, re, socket, subprocess, sys, time
import xml.etree.ElementTree as E

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
NAME = os.environ.get("HOMEPORT_PRACTICE", "")   # which practice PC, when several run side by side
BASE = os.path.expanduser("~/.cache/homeport/practice") + (f"-{NAME}" if NAME else "")
BIN, HOME = f"{BASE}/bin", f"{BASE}/home"
PKG = "app.homeport.dev"      # the side-by-side test copy, never the owner's app
ENV = {k: v for k, v in os.environ.items() if not k.startswith("LISTEN_")}


class Stop(Exception):
    """The run can't go on (as opposed to one check failing)."""


def sh(cmd, timeout=60, **kw):
    r = subprocess.run(cmd, capture_output=True, timeout=timeout, env=ENV, **kw)
    return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")


def until(test, secs, step=0.4):
    """Waits until test() is true; returns its value (or the last false one)."""
    end = time.time() + secs
    while True:
        v = test()
        if v or isinstance(v, E.Element) or time.time() > end:   # a screen part without children counts as False
            return v
        time.sleep(step)


class PC:
    """The practice PC."""
    tool = f"{ROOT}/tools/practice-pc.sh"

    def run(self, *cmd, timeout=40):
        c, out, err = sh([self.tool, "run", *cmd], timeout)
        return out if c == 0 else out + err

    def start(self):
        c, out, err = sh([self.tool, "start"], 90)
        if c: raise Stop("the practice PC didn't start: " + out + err)

    def restart_host(self): sh([self.tool, "host"], 60)
    def stop_host(self): self.run("pkill", "-x", "homeport")
    def code(self): return sh([self.tool, "code"], 40)[1].strip()
    def shot(self, path): sh([self.tool, "shot", path], 30)
    @staticmethod
    def changed(a, b, w):
        """How much of the window `w` looks different in two pictures (0 to 1). A blinking cursor is next to nothing, a scrolled page is a lot."""
        from PIL import Image, ImageChops
        box = tuple(round(v) for v in (w["x"] + 20, w["y"] + w["h"] * .3, w["x"] + w["w"] - 30, w["y"] + w["h"] * .9))
        x, y = (Image.open(p).convert("L").crop(box) for p in (a, b)); d = ImageChops.difference(x, y).point(lambda v: 255 if v > 40 else 0)
        return d.histogram()[255] / (d.width * d.height)

    def open(self, *cmd): subprocess.run([self.tool, "open", *cmd], env=ENV, timeout=30)
    def close(self, name): self.run("pkill", "-9", "-x", name)   # -9: no "save first?" question left behind

    def tidy(self): self.run("bash", "-c", "find ~ -name '*.kate-swp' -delete")   # no "not closed properly" bars after close()

    # its clipboard
    def clip(self): return self.run("qdbus6", "org.kde.klipper", "/klipper", "getClipboardContents").removesuffix("\n")
    def set_clip(self, text): self.run("qdbus6", "org.kde.klipper", "/klipper", "setClipboardContents", text)

    # its files (seen from outside the box)
    def path(self, p): return f"{HOME}/{p}"
    def read(self, p):
        try:
            with open(self.path(p), "rb") as f: return f.read()
        except OSError: return None

    # Homeport's own log in there
    def mark(self):
        with open(f"{HOME}/log/homeport", "rb") as f: return len(f.read())
    def since(self, m):
        with open(f"{HOME}/log/homeport", "rb") as f: return f.read()[m:].decode("utf-8", "replace")

    def ask(self, op, **kw):
        """Asks Homeport what its own window asks it (status, sending files…)."""
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(20); s.connect(f"{BASE}/run/homeport/control.sock")
            s.sendall((json.dumps({"op": op, **kw}) + "\n").encode()); buf = b""
            while not buf.endswith(b"\n"):
                d = s.recv(65536)
                if not d: break
                buf += d
        return json.loads(buf)
    def transfers(self): return self.ask("status").get("transfers", [])
    def kwin(self, js):
        """Runs a window script in KDE; returns what it prints."""
        tag = f"LIST{time.time_ns()}"
        with open(self.path(".w.js"), "w") as f: f.write(f"print('{tag}');" + js + f"; print('END{tag}');")
        self.run("bash", "-c", "n=$(qdbus6 org.kde.KWin /Scripting loadScript /home/practice/.w.js w$RANDOM); qdbus6 org.kde.KWin /Scripting/Script$n run; qdbus6 org.kde.KWin /Scripting/Script$n stop")
        def out():
            with open(f"{HOME}/log/kwin", errors="replace") as f: t = f.read()
            return t.partition(tag)[2].partition("END" + tag)[0] if "END" + tag in t else None
        return [l.removeprefix("js: ").removeprefix("qml: ") for l in (until(out, 3, 0.05) or "").splitlines() if l.strip()]
    def windows(self):
        """Titles of the open windows (also those of the file picker)."""
        return [w[4:] for w in self.kwin("for (const w of workspace.windowList()) print('WIN:' + w.caption)") if w.startswith("WIN:") and w[4:].strip()]
    def window(self, title):
        """Place of the first window whose title contains `title`: dict of x, y, w, h, active, max; None if there is none."""
        js = ("for (const w of workspace.windowList()) if (w.caption.includes(" + json.dumps(title) + ")) print('G:' + JSON.stringify({x: w.x, y: w.y, "
              "w: w.width, h: w.height, active: w.active, mini: w.minimized, client: w.clientGeometry.y - w.y}))")
        g = [l[2:] for l in self.kwin(js) if l.startswith("G:")]
        return json.loads(g[0]) if g else None
    def pointer(self):
        p = [l[2:].split(",") for l in self.kwin("print('P:' + workspace.cursorPos.x + ',' + workspace.cursorPos.y)") if l.startswith("P:")]
        return (float(p[0][0]), float(p[0][1])) if p else None
    def place(self, title, x, y, w, h):
        """Puts a window where the test wants it, and in front."""
        self.kwin("for (const w of workspace.windowList()) if (w.caption.includes(" + json.dumps(title) + f")) {{ w.frameGeometry = {{x: {x}, y: {y}, width: {w}, height: {h}}}; workspace.activeWindow = w }}")


class Phone:
    def __init__(self, serial, out):
        if not serial.startswith("emulator-"):
            raise Stop("these tests only run on test devices (emulators), never on a real phone")
        self.s, self.out, self.taps = serial, out, []   # taps: labelled things touched so far (the jobs count them)
        # An earlier run may have been cut off anywhere: upright, on a good line.
        self.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 0; cmd connectivity airplane-mode disable; svc wifi enable; svc data enable; su 0 sh -c 'tc qdisc del dev wlan0 root; tc filter del dev wlan0 ingress prio 100; ip link del ifb9' 2>/dev/null"); time.sleep(1.5)
        self.w, self.h = self.size()

    def adb(self, *a, timeout=60): return sh(["adb", "-s", self.s, *a], timeout)
    def sh(self, cmd, timeout=60): return self.adb("shell", cmd, timeout=timeout)[1].replace("\r", "")

    def size(self):
        m = re.search(r"cur=(\d+)x(\d+)", self.sh("dumpsys window displays"))
        return (int(m[1]), int(m[2])) if m else (1440, 3120)

    def shot(self, name):
        p = f"{self.out}/{name}.png"
        with open(p, "wb") as f:
            subprocess.run(["adb", "-s", self.s, "exec-out", "screencap", "-p"], stdout=f, timeout=30, env=ENV)
        return p

    # -- what is on the screen
    def nodes(self):
        for _ in range(3):
            x = sh(["adb", "-s", self.s, "exec-out", "rm -f /sdcard/hp.xml; uiautomator dump /sdcard/hp.xml >/dev/null 2>&1; cat /sdcard/hp.xml"], 30)[1]
            try: return list(E.fromstring(x[x.index("<?xml"):]).iter("node"))
            except (ValueError, E.ParseError): time.sleep(0.4)
        return []

    @staticmethod
    def box(n): return [int(v) for v in re.findall(r"\d+", n.get("bounds"))]

    def find(self, what, part=False, nodes=None):
        """The first thing on the screen whose text or description is `what`."""
        for n in nodes if nodes is not None else self.nodes():
            for v in (n.get("text"), n.get("content-desc")):
                if v and (v == what or (part and what in v)): return n
        return None

    def seen(self, what, secs=0, part=False): return until(lambda: self.find(what, part) is not None, secs)
    def texts(self): return [t for n in self.nodes() for t in (n.get("text"), n.get("content-desc")) if t]

    def tap_at(self, x, y): self.sh(f"input tap {int(x)} {int(y)}")
    def tap(self, what, secs=6, part=False):
        n = until(lambda: self.find(what, part), secs)
        if n is None:
            self.shot("cant-find")
            raise Stop(f"couldn't find '{what}' on the phone. On the screen: {self.texts()[:25]}")
        x1, y1, x2, y2 = self.box(n); self.taps.append(what)
        self.tap_at((x1 + x2) / 2, (y1 + y2) / 2)

    def touch(self, *steps):
        """Finger gestures, also with several fingers; see PhoneTouch.java for how they are written."""
        said = self.sh("CLASSPATH=/data/local/tmp/phone.dex app_process / PhoneTouch " + " ".join(f"'{s}'" for s in steps))
        if said.strip(): raise Stop("the gesture didn't work: " + said[:300])

    def hold(self, what, ms=3300):
        n = until(lambda: self.find(what), 6)
        if n is None: raise Stop(f"couldn't find '{what}' to hold")
        x1, y1, x2, y2 = self.box(n); x, y = (x1 + x2) // 2, (y1 + y2) // 2
        self.sh(f"input swipe {x} {y} {x} {y} {ms}")

    def toasts(self, secs=4, stop=None):
        """The short messages Android shows during the next `secs` seconds (ends early once one contains `stop`)."""
        got, end = [], time.time() + secs
        while time.time() < end:
            for t in re.findall(r"TextToastRecord\{.*? text=(.*?) duration=", self.sh("dumpsys notification | grep TextToastRecord")):
                if t not in got: got.append(t)
            if stop and any(stop in t for t in got): break
            time.sleep(0.15)
        return got

    def says(self, part, secs=5):
        """What the phone tells the person that contains `part`: on the screen or as a short message; '' if nothing does."""
        end = time.time() + secs
        while time.time() < end:
            for t in self.toasts(0.1) + self.texts():
                if part.lower() in t.lower(): return t
        return ""

    # -- its clipboard
    def _clip(self, *a): return self.sh("CLASSPATH=/data/local/tmp/phone.dex app_process / PhoneClip " + " ".join(a))
    def clip(self):
        m = re.search(r"clip:(\S*)", self._clip("get"))
        return base64.b64decode(m[1]).decode() if m else None
    def set_clip(self, text):
        with open(f"{self.out}/clip.txt", "wb") as f: f.write(text.encode())
        self.adb("push", f"{self.out}/clip.txt", "/data/local/tmp/clip.txt")
        said = self._clip("setfile", "/data/local/tmp/clip.txt")
        if said.strip(): raise Stop("the test phone's clipboard didn't take the text: " + said[:200])

    def chip(self, name):
        """Taps a key in the row above the phone keyboard, sliding the row along until it shows."""
        if self.find("Hide") is None: self.card("Keyboard"); self.seen("Hide", 4)
        for way in (-1, -1, -1, 1, 1, 1, 1, 1):
            ns = self.nodes(); n = self.find(name, nodes=ns); hide = self.find("Hide", nodes=ns)
            if n is not None and self.box(n)[2] - self.box(n)[0] > 60:
                x1, y1, x2, y2 = self.box(n); self.taps.append(name); self.tap_at((x1 + x2) / 2, (y1 + y2) / 2); time.sleep(0.3); return
            if hide is None: raise Stop("the key row isn't there")
            y = (self.box(hide)[1] + self.box(hide)[3]) // 2; a, b = int(self.w * .85), int(self.w * .4)
            self.taps.append("slide the key row"); self.sh(f"input swipe {a if way < 0 else b} {y} {b if way < 0 else a} {y} 300"); time.sleep(0.6)
        raise Stop(f"no '{name}' key")

    def ctrl(self, letter):
        """Ctrl and a letter, with the on-screen Ctrl key."""
        self.chip("Ctrl"); self.sh(f"input text {letter}"); time.sleep(0.7)

    # -- the app
    def applog(self, start=0):
        t = self.sh(f"cat /sdcard/Android/data/{PKG}/files/devlog/app.log 2>/dev/null || run-as {PKG} cat /sdcard/Android/data/{PKG}/files/devlog/app.log")
        return t.splitlines()[start:]
    def logmark(self): return len(self.applog())

    def install(self):
        self.sh(f"pm uninstall {PKG}")
        c, o, e = self.adb("install", "-r", f"{BIN}/homeport-test.apk", timeout=120)
        if "Success" not in o: raise Stop("the test app didn't install: " + o + e)
        self.adb("push", f"{BIN}/phone.dex", "/data/local/tmp/phone.dex")
        prefs = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><map><boolean name="confirmWake" value="false" /><boolean name="autoMic" value="false" /></map>'
        b = base64.b64encode(prefs.encode()).decode()
        self.sh(f"run-as {PKG} sh -c 'mkdir -p shared_prefs && echo {b} | base64 -d > shared_prefs/homeport.xml'")

    def front(self): return PKG in self.sh("dumpsys activity activities | grep -m1 -E 'topResumedActivity|mResumedActivity'")
    def open_app(self): self.sh(f"am start -W -n {PKG}/app.homeport.MainActivity")

    def pair(self, pc):
        self.open_app()
        self.tap("Add your PC", 15); self.tap("Type the code instead", 8)
        n = until(lambda: next((n for n in self.nodes() if n.get("class") == "android.widget.EditText"), None), 8)
        if n is None: raise Stop("no box for the pairing code")
        x1, y1, x2, y2 = self.box(n); self.tap_at((x1 + x2) / 2, (y1 + y2) / 2); time.sleep(0.5)
        self.sh(f"input text '{pc.code()}'"); time.sleep(0.4); self.sh("input keyevent KEYCODE_ENTER")
        if not self.seen("You can now connect to it from anywhere.", 30): self.shot("pairing"); raise Stop("pairing didn't finish")

    def connect(self, pc, from_pairing=False):
        m = pc.mark()
        if from_pairing: self.tap("Connect now")
        else:
            if not self.front(): self.open_app()
            self.tap("Practice PC", 25)
        if not until(lambda: " connected." in pc.since(m), 25): self.shot("connect"); raise Stop("the phone didn't connect")
        # The first session ever opens with a help card over everything.
        if from_pairing: self.tap("Got it", 10)
        if self.seen("Got it", 1): self.tap("Got it")
        if not self.seen("Controls", 10): raise Stop(f"no Controls handle after connecting: {self.texts()[:15]}")

    def still(self, what):
        """Waits until something no longer moves: the keyboard may just be opening by itself and push it up."""
        a = None
        for _ in range(8):
            n = self.find(what); b = self.box(n) if n is not None else None
            if b and a == b: return b
            a = b
    def panel(self):
        if self.find("End Session (hold)") is not None: return
        self.still("Controls")
        self.tap("Controls"); self.seen("End Session (hold)", 3)
    def card(self, what): self.panel(); self.tap(what)
    def close_panel(self):
        if self.find("End Session (hold)") is not None: self.tap("Close"); time.sleep(0.5)
    def quiet(self):
        """Back to the plain picture: no controls, no keyboard."""
        self.close_panel()
        if self.find("Hide") is not None: self.tap("Hide"); time.sleep(0.6)
    def notes(self):
        """What Homeport shows in the notification shade right now, as text ('' if nothing)."""
        t = self.sh("dumpsys notification --noredact"); t = t[:t.find("\n  mArchive")] if "\n  mArchive" in t else t
        own = [b for b in re.split(r"\n\s+NotificationRecord\(", t)[1:] if f"pkg={PKG} " in b[:300]]
        return " ".join(re.findall(r"(?:android\.(?:title|text|subText|progress)=[^\n]*|\[\d+\] \"[^\"]*\")", " ".join(own)))
    def end_any(self):
        """Back to the start screen from wherever a failed step left the phone."""
        self.sh(f"am force-stop {PKG}"); time.sleep(1); self.open_app(); time.sleep(1.5)
    def end(self):
        self.panel(); self.hold("End Session (hold)"); time.sleep(1.5)

    def crashes(self):
        t = self.sh("logcat -d -b crash")
        i = t.find("Process: " + PKG)
        return "" if i < 0 else t[max(0, i - 200): i + 1500]


def read_spot(pic, text):
    """Where `text` stands in a picture (read with tesseract): the middle of its first word, or None. For what the screen reader can't see: the PC's windows, and a notification that never stops moving."""
    from PIL import Image, ImageOps
    want, big = text.split(), pic + ".big.png"
    for light in (False, True):      # dark letters first, then light ones on a coloured button
        im = Image.open(pic).convert("L"); im = ImageOps.invert(im).point(lambda v: 0 if v < 60 else 255) if light else im
        im.resize((im.width * 2, im.height * 2)).save(big)
        rows = csv.DictReader(io.StringIO(sh(["tesseract", big, "-", "--psm", "11", "tsv"], 90)[1]), delimiter="\t", quoting=csv.QUOTE_NONE)
        words = [w for w in rows if (w["text"] or "").strip()]; os.remove(big)
        for a in range(len(words)):
            got = words[a:a + len(want)]
            if [w["text"].rstrip(".…") for w in got] == [w.rstrip(".…") for w in want]:
                return tuple((int(got[0][s]) + int(got[0][d]) // 2) // 2 for s, d in (("left", "width"), ("top", "height")))
    return None


class Line:
    """The phone's wifi, made worse on purpose."""
    def __init__(self, ph): self.ph = ph
    def su(self, *cmds): return self.ph.sh("su 0 sh -c '" + "; ".join(cmds) + "' 2>&1")
    def set(self, how):
        """`how`: what netem should do ("delay 60ms 10ms loss 1% rate 8mbit"), each way."""
        self.good()
        # Without wifi the phone quietly uses its other connection, and every line would look like a good one.
        if not until(lambda: "inet " in self.ph.sh("ip -4 addr show wlan0"), 20): raise Stop("the test phone's wifi is off or gone: start the phone again")
        said = self.su("ip link add ifb9 type ifb", "ip link set ifb9 up", f"tc qdisc add dev ifb9 root netem limit 4000 {how}",
                       "tc filter add dev wlan0 ingress prio 100 protocol all matchall action mirred egress redirect dev ifb9", f"tc qdisc add dev wlan0 root netem limit 4000 {how}")
        if "netem" not in self.su("tc qdisc show dev wlan0") or "netem" not in self.su("tc qdisc show dev ifb9"): raise Stop("the bad line can't be made here: " + said[:200])
    def good(self): self.su("tc qdisc del dev wlan0 root", "tc filter del dev wlan0 ingress prio 100", "ip link del ifb9")
    def mobile(self, on): self.ph.sh(f"svc wifi {'disable' if on else 'enable'}")


class Report:
    def __init__(self, out, name):
        self.out, self.name, self.rows, self.t0 = out, name, [], time.time()
    def check(self, name, good, detail=""):
        self.rows.append((name, bool(good), detail))
        line = f"{'ok  ' if good else 'FAIL'} {name}" + (f"  ({detail})" if detail else "")
        print(line, flush=True)
        with open(f"{self.out}/results.txt", "a") as f: f.write(line + "\n")
        return bool(good)
    def done(self):
        bad = [r for r in self.rows if not r[1]]
        print(f"\n{self.name}: {len(self.rows) - len(bad)} of {len(self.rows)} ok, {time.time() - self.t0:.0f} s. Pictures: {self.out}")
        return 1 if bad else 0


def sha(b): return None if b is None else hashlib.sha256(b).hexdigest()[:16]
