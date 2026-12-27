"""Files between a test phone and the practice PC. Every file is compared byte for byte (by checksum) on the other side."""
import os, random, re, shlex, time, urllib.parse
from kit import *

PCDIR, PHDIR = "Downloads/Homeport", "/sdcard/Download/Homeport"
# Android allows no " in a file's name and makes it _ .
def on_phone(name): return name.replace('"', "_")
ODD = ["Bilder från Zoë 👋 (1) #50%.txt", "it's a \"test\" & more.txt", "no ending", "dots.in.name.tar.gz"]


def make(size, seed=1): return random.Random(seed).randbytes(size)
def ph_sha(ph, path): return ph.sh(f"sha256sum {shlex.quote(path)} 2>/dev/null").split(" ")[0].lstrip("\\")[:16]
def ph_put(ph, name, data, fresh=True):
    if fresh: ph.sh("rm -rf /sdcard/Download/test")   # so the picker shows it without scrolling
    p = f"{ph.out}/up.bin"
    with open(p, "wb") as f: f.write(data)
    ph.sh("mkdir -p /sdcard/Download/test"); ph.adb("push", p, f"/data/local/tmp/up.bin", timeout=300)
    q = shlex.quote(f"/sdcard/Download/test/{name}")
    ph.sh(f"cp /data/local/tmp/up.bin {q} && rm /data/local/tmp/up.bin && am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://{urllib.parse.quote(f"/sdcard/Download/test/{name}")}' >/dev/null", timeout=300)
def pc_put(pc, name, data):
    os.makedirs(pc.path("Documents"), exist_ok=True)
    with open(pc.path(f"Documents/{name}"), "wb") as f: f.write(data)
    return f"/home/practice/Documents/{name}"
def got_pc(pc, name, data, secs=30): return until(lambda: sha(pc.read(f"{PCDIR}/{name}")) == sha(data), secs)
def got_ph(ph, name, data, secs=30): return until(lambda: ph_sha(ph, f"{PHDIR}/{name}") == sha(data), secs)
def leftovers(pc): return [f for f in os.listdir(pc.path(PCDIR)) if f.endswith(".part")] if os.path.isdir(pc.path(PCDIR)) else []


def to_folder(ph, name):
    """In Android's file picker or Files app: to the folder with the test files. Its side menu slides in and can swallow a tap, so like a person: look, and tap again."""
    for _ in range(4):
        if ph.seen(name, 5): return
        if ph.find("test") is None:
            if ph.find("Downloads") is None or ph.find("Show roots") is not None: ph.tap("Show roots", 6)
            time.sleep(1); ph.still("Downloads"); ph.tap("Downloads", 6)
        if ph.seen("test", 4): ph.still("test"); ph.tap("test")
    if not ph.seen(name, 5): ph.shot("picker"); raise Stop(f"can't get to {name} in Android's file picker: {ph.texts()[:20]}")


def mark(ph, names):
    ph.hold(names[0], 900); time.sleep(0.6)
    for n in names[1:]: ph.tap(n)


def pick_on_phone(ph, names):
    """Chooses files in Android's own file picker: opens the folder, then taps (or holds, for several)."""
    to_folder(ph, names[0])
    if len(names) == 1: ph.tap(names[0], 8); return
    mark(ph, names)
    ph.tap("Select" if ph.seen("Select", 3) else "Open", 5)


def slow(ph, on):   # about a home Wi-Fi's worth of a slow day, so there is time to do things mid-way
    Line(ph).set("delay 5ms rate 20mbit") if on else Line(ph).good()


def share(ph, names, to="Homeport test"):
    """Shares files from Android's own Files app, through its Share menu, as a person does."""
    ph.sh("am force-stop com.google.android.documentsui; am start -W -n com.google.android.documentsui/com.android.documentsui.files.FilesActivity")
    to_folder(ph, names[0]); mark(ph, names); ph.tap("Share", 6); ph.seen("Sharing", 5, part=True); time.sleep(1)
    ph.sh(f"input swipe {ph.w // 2} {int(ph.h * .75)} {ph.w // 2} {int(ph.h * .2)} 400"); ph.still(to)   # all apps, not only the first five
    if not ph.seen(to, 3): ph.shot("share-menu"); raise Stop(f"no {to} in Android's Share menu: {ph.texts()[:25]}")
    ph.tap(to)


def under_way(pc, secs=20):
    """Waits until a file is really moving; returns how far it is."""
    return until(lambda: next((t["done"] for t in pc.transfers() if 0 < t["done"] < t["total"]), 0), secs, 0.2)


def run(ph, pc, r):
    """All parts, or those named in FILES ("send recv get cancel leave share trouble full")."""
    ph.sh("rm -rf /sdcard/Download/test /sdcard/Download/Homeport")
    photo, movie = make(3_500_000), make(60_000_000, 3)
    def home():
        """Back in a running session, wherever the last step left the phone."""
        if not ph.front(): ph.open_app(); time.sleep(1.5)
        if ph.seen("Try again", 1): ph.tap("Try again")
        if not ph.seen("Controls", 40 if ph.find("Cancel") else 5): ph.connect(pc)   # "Cancel": it is getting the connection back by itself

    def send():
        # ---- phone to PC, with the controls' Send File
        ph_put(ph, "photo.jpg", photo); ph.card("Send File"); asked = ph.seen("Allow", 4)
        if asked: ph.tap("Allow")
        r.check("The first Send File asks once if Homeport may show notifications", asked)
        pick_on_phone(ph, ["photo.jpg"])     # and never again: every later Send File goes straight to the picker
        said = ph.says("Sent photo.jpg", 15)
        r.check("Phone to PC: a photo arrives unchanged", got_pc(pc, "photo.jpg", photo), said)
        r.check("Phone to PC: the phone says it was sent, the session goes on", said and ph.seen("Controls", 5), said)
        ph.card("Send File"); pick_on_phone(ph, ["photo.jpg"])
        r.check("Phone to PC: the same name again keeps both", got_pc(pc, "photo (1).jpg", photo) and got_pc(pc, "photo.jpg", photo))
        ph_put(ph, "slowly.jpg", photo); ph.card("Send File"); ph.seen("slowly.jpg", 6); time.sleep(40); pick_on_phone(ph, ["slowly.jpg"])
        r.check("Phone to PC: choosing for 40 seconds, the file still goes", got_pc(pc, "slowly.jpg", photo, 25))
        back = until(lambda: pc.ask("status").get("session"), 15)
        r.check("... and the session comes back by itself", back and ph.seen("Controls", 8), ph.texts()[:8])
        if not back: ph.end_any(); ph.connect(pc)
        several = {f"trip {i}.bin": make(400_000 + i, i) for i in range(1, 4)}
        for i, (n, d) in enumerate(several.items()): ph_put(ph, n, d, fresh=not i)
        ph.card("Send File"); pick_on_phone(ph, list(several))
        r.check("Phone to PC: three files at once", all(got_pc(pc, n, d) for n, d in several.items()))
        ph_put(ph, "empty.txt", b""); ph.card("Send File"); pick_on_phone(ph, ["empty.txt"])
        r.check("Phone to PC: an empty file", until(lambda: pc.read(f"{PCDIR}/empty.txt") == b"", 10))
        ph_put(ph, ODD[0], b"odd name"); ph.card("Send File"); pick_on_phone(ph, [ODD[0]])
        r.check("Phone to PC: accents, emoji and signs in the name", got_pc(pc, ODD[0], b"odd name", 10))

    def recv():
        # ---- PC to phone, as Homeport's window asks for it
        ph.sh("rm -rf /sdcard/Download/Homeport")
        pc.ask("send_files", paths=[pc_put(pc, "report.pdf", photo)]); said = ph.says("Saved report.pdf", 15)
        r.check("PC to phone: a file arrives unchanged", got_ph(ph, "report.pdf", photo), said)
        r.check("PC to phone: the phone says where it is", "Download" in said, said)
        pc.ask("send_files", paths=["/home/practice/Documents/report.pdf"])
        r.check("PC to phone: the same name again keeps both", got_ph(ph, "report (1).pdf", photo))
        odd = {n: make(1000 + i, i) for i, n in enumerate(ODD)}
        pc.ask("send_files", paths=[pc_put(pc, n, d) for n, d in odd.items()])
        lost = [n for n, d in odd.items() if not got_ph(ph, on_phone(n), d, 12)]
        r.check("PC to phone: four odd names at once", not lost, f"missing: {lost}, there: {ph.sh(f'ls {PHDIR}').split(chr(10))}" if lost else "")
        pc.ask("send_files", paths=[pc_put(pc, "nothing.txt", b"")])
        r.check("PC to phone: an empty file", until(lambda: ph.sh(f"stat -c %s '{PHDIR}/nothing.txt' 2>/dev/null").strip() == "0", 10))
        big = make(200_000_000, 9); t = time.time()
        pc.ask("send_files", paths=[pc_put(pc, "movie.mkv", big)])
        r.check("PC to phone: 200 MB arrives unchanged", got_ph(ph, "movie.mkv", big, 240), f"{time.time() - t:.0f} s")
        ph.sh(f"rm {PHDIR}/movie.mkv")

    def get():
        # ---- Get File: the phone asks for a file, picks it on the PC's screen
        want = make(700_000, 5); pc_put(pc, "wanted.zip", want)
        ph.panel()
        if r.check("Get File is in the phone's quick menu", ph.seen("Get File", 2)):
            ph.tap("Get File")
            opened = until(lambda: any("phone" in w.lower() for w in pc.windows()), 10); time.sleep(1.5); ph.shot("get-file"); pc.shot(f"{ph.out}/get-file-pc.png")
            r.check("Get File opens the PC's file picker", opened, pc.windows()[-6:])
            ph.sh("input text /home/practice/Documents/wanted.zip"); time.sleep(0.5); ph.sh("input keyevent 66")
            r.check("Get File: the chosen file arrives on the phone unchanged", got_ph(ph, "wanted.zip", want, 20))
        else: ph.close_panel()

    def cancel():
        pc.ask("send_files", paths=[pc_put(pc, "cancel-me.mkv", movie)]); under_way(pc)
        c = ph.seen("Cancel", 3, part=True)
        if c: ph.tap("Cancel", part=True)
        r.check("Cancel on the phone stops a file from the PC", c and until(lambda: not pc.transfers(), 8))
        r.check("... and leaves nothing half-finished on the phone", c and until(lambda: not ph.sh(f"ls {PHDIR} | grep cancel-me; run-as {PKG} ls cache/incoming 2>/dev/null").strip(), 8))
        until(lambda: not pc.transfers(), 120)
        ph_put(ph, "upload.mkv", movie); ph.card("Send File"); pick_on_phone(ph, ["upload.mkv"]); under_way(pc)
        c = ph.seen("Cancel", 3, part=True)
        if c: ph.tap("Cancel", part=True)
        r.check("Cancel on the phone stops a file to the PC", c and until(lambda: not pc.transfers(), 8) and not leftovers(pc) and pc.read(f"{PCDIR}/upload.mkv") is None)
        until(lambda: not pc.transfers(), 120)
        trio = [f"many {i}.mkv" for i in (1, 2, 3)]
        for i, n in enumerate(trio): ph_put(ph, n, movie[:30_000_000] + bytes([i]), fresh=not i)
        ph.card("Send File"); pick_on_phone(ph, trio); under_way(pc); ph.shot("three-files"); shown = ph.seen("(+2)", 3, part=True)
        r.check("Three files: the phone shows that two more wait", shown, ph.texts()[:8])
        if ph.seen("Cancel", 3, part=True): ph.tap("Cancel", part=True)
        said = ph.says("Cancelled", 5); time.sleep(4)
        r.check("Cancel with more waiting stops them all and says how many went", said and not pc.transfers() and not leftovers(pc) and all(pc.read(f"{PCDIR}/{n}") is None for n in trio), said)
        pc.ask("send_files", paths=["/home/practice/Documents/cancel-me.mkv"]); under_way(pc)
        ids = [t["id"] for t in pc.transfers()]
        a = pc.ask("cancel_transfer", id=ids[0]) if ids else {}
        said = ph.says("cancel", 5)
        r.check("Cancel on the PC stops it and the phone says so", a.get("result") == "ok" and until(lambda: not pc.transfers(), 5) and said, said or a)
        until(lambda: not pc.transfers(), 120)

    def leave():
        # ---- leaving mid-way
        pc.ask("send_files", paths=[pc_put(pc, "keep-going.mkv", movie)]); under_way(pc)
        ph.sh("input keyevent KEYCODE_HOME"); time.sleep(1.5); note = ph.notes()
        r.check("Leaving Homeport: a notification shows the file and can cancel it", "keep-going.mkv" in note and "Cancel" in note, note[:300] or "no notification")
        r.check("Leaving Homeport: a file from the PC still finishes", got_ph(ph, "keep-going.mkv", movie, 100))
        r.check("... and the notification goes away", until(lambda: "keep-going.mkv" not in ph.notes(), 8), ph.notes()[:300])
        r.check("Leaving Homeport: nobody controls the PC any more", pc.ask("status").get("session") is None)
        ph.open_app(); time.sleep(2)
        if not ph.seen("Controls", 2): ph.connect(pc)
        ph_put(ph, "keep-up.mkv", movie); ph.card("Send File"); pick_on_phone(ph, ["keep-up.mkv"]); under_way(pc)
        ph.sh("input keyevent KEYCODE_SLEEP")
        r.check("Phone locked: a file to the PC still finishes", got_pc(pc, "keep-up.mkv", movie, 100))
        ph.sh("input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard"); time.sleep(1.5)
        if not ph.front(): ph.open_app()
        if not ph.seen("Controls", 3): ph.connect(pc)

    def share_menu():
        # ---- from another app's Share menu, then away: the second file is only opened long after that app and the share screen are gone
        pair = {"shared 1.mkv": movie[:30_000_000], "shared 2.mkv": movie[30_000_000:]}
        for i, (n, d) in enumerate(pair.items()): ph_put(ph, n, d, fresh=not i)
        share(ph, list(pair)); going = under_way(pc); time.sleep(1); ph.shot("sharing"); says = ph.texts()
        r.check("Shared from another app: the screen says which file and how far", any("File 1 of 2: shared 1.mkv" in t for t in says), says[:10])
        ph.sh("input keyevent KEYCODE_HOME; am force-stop com.google.android.documentsui")
        r.check("Shared from another app, then away: both files still finish", going and all(got_pc(pc, n, d, 100) for n, d in pair.items()), going)
        ph.sh(f"am start -a android.intent.action.SEND -t video/x-matroska --eu android.intent.extra.STREAM content://media/external/file/999999 -n {PKG}/app.homeport.ShareActivity")
        said = ph.says("Couldn't send", 10)
        r.check("Shared without leave to read it: the phone says so", "can't be opened" in said, said or ph.texts()[:10])
        if ph.seen("Close", 2): ph.tap("Close")
        pc.ask("status"); ph.open_app(); time.sleep(1.5)
        if not ph.seen("Controls", 2): ph.connect(pc)
        ph_put(ph, "note-cancel.mkv", movie); ph.card("Send File"); pick_on_phone(ph, ["note-cancel.mkv"]); under_way(pc)
        ph.sh("input keyevent KEYCODE_HOME; cmd statusbar expand-notifications"); time.sleep(1.5); c = read_spot(ph.shot("notification"), "Cancel")
        if c: ph.tap_at(*c); time.sleep(1)
        ph.sh("cmd statusbar collapse")
        r.check("Cancel in the notification stops the file", c and until(lambda: not pc.transfers(), 8) and pc.read(f"{PCDIR}/note-cancel.mkv") is None and not leftovers(pc))
        until(lambda: not pc.transfers(), 60); ph.open_app(); time.sleep(1.5)
        if not ph.seen("Controls", 2): ph.connect(pc)

    def trouble():
        # ---- trouble
        ph_put(ph, "cut.mkv", movie); ph.card("Send File"); pick_on_phone(ph, ["cut.mkv"]); under_way(pc)
        ph.sh("svc wifi disable; svc data disable"); t = time.time(); said = ph.says("Couldn't send cut.mkv", 100)
        r.check("Internet gone mid-way: the phone says what happened", "connection" in said, f"{said or ph.texts()[:10]} after {time.time() - t:.0f} s")
        r.check("... and no half file is left on the PC", until(lambda: not leftovers(pc) and pc.read(f"{PCDIR}/cut.mkv") is None, 60), leftovers(pc) or "")
        # ---- the line breaks while the PC sends: the phone fetches it again by itself
        ph.sh("svc wifi enable; svc data enable"); time.sleep(5); slow(ph, True)
        if not ph.front(): ph.open_app()
        if not ph.seen("Controls", 40): ph.connect(pc)
        pc.ask("send_files", paths=[pc_put(pc, "again.mkv", movie)]); under_way(pc)
        ph.sh("svc wifi disable; svc data disable"); time.sleep(40); ph.sh("svc wifi enable; svc data enable"); time.sleep(3); slow(ph, True)
        r.check("Internet gone for 40 s while the PC sends: the file arrives after all", got_ph(ph, "again.mkv", movie, 150), ph.texts()[:10])

    def full():
        free = int(ph.sh("df -k /data | tail -1").split()[3]); ph.sh(f"fallocate -l {(free - 40_000) * 1024} /data/local/tmp/full.bin")
        pc.ask("send_files", paths=[pc_put(pc, "too-big.mkv", movie)]); said = ph.says("too-big.mkv.", 40)
        ph.sh("rm -f /data/local/tmp/full.bin")
        r.check("Phone full: it says so in plain words", "space" in said.lower() or "full" in said.lower(), said or "nothing said")
        r.check("Phone full: nothing half-finished stays behind", "too-big" not in ph.sh(f"ls {PHDIR}") and not ph.sh(f"run-as {PKG} ls cache/incoming 2>/dev/null").strip())

    parts = {"send": send, "recv": recv, "get": get, "cancel": cancel, "leave": leave, "share": share_menu, "trouble": trouble, "full": full}
    todo = os.environ.get("FILES", "").split() or list(parts)
    if todo[0] != "send": ph.sh(f"pm grant {PKG} android.permission.POST_NOTIFICATIONS")   # "send" answers that question by hand
    for name in todo:
        slow(ph, name in ("cancel", "leave", "share", "trouble"))
        try: parts[name]()
        finally: slow(ph, False); ph.sh("svc wifi enable; svc data enable")
        if name in ("cancel", "leave", "share", "trouble"): time.sleep(3)
        home()
