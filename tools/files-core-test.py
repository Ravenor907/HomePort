#!/usr/bin/env python3
"""Files between a practice PC and a test client, without a phone: the PC side and the shared phone core.
  tools/practice-pc.sh build pc && tools/files-core-test.py     (about four minutes)
Every file is compared by checksum. Exit 0 if everything is ok."""
import os, shutil, signal, sys, time
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "practice"))
from kit import *

OUT = f"{BASE}/files-core"; IN = f"{OUT}/got"
CLIENT = f"{BIN}/testclient"
BIG = 6_000_000_000   # only ever cut short; a sparse file, so it takes no room


def start(*a, cwd=None):
    """Starts the test client; its lines land in .out as they come."""
    name = f"{OUT}/client-{time.time():.3f}.txt"
    p = subprocess.Popen([CLIENT, *a], stdout=open(name, "w"), stderr=subprocess.STDOUT, cwd=cwd or OUT, env=dict(ENV, TMPDIR=OUT))  # on the disk: /tmp is memory, and the files are big
    p.lines = lambda: open(name).read()
    return p
def said(p, text, secs=10): return until(lambda: text in p.lines(), secs, 0.1)
def finish(p, secs=60):
    try: p.wait(secs)
    except subprocess.TimeoutExpired: p.kill()
    return p.lines()
def doc(pc, name, data=None, size=None):
    os.makedirs(pc.path("Documents"), exist_ok=True)
    with open(pc.path(f"Documents/{name}"), "wb") as f:
        if data is not None: f.write(data)
        else: f.truncate(size)
    return f"/home/practice/Documents/{name}"
def got(name):
    try:
        with open(f"{IN}/{name}", "rb") as f: return f.read()
    except OSError: return None
def event(pc, text, secs=8): return until(lambda: next((l["text"] for l in reversed(pc.ask("status")["log"]) if text in l["text"]), ""), secs)


def main():
    shutil.rmtree(OUT, ignore_errors=True); os.makedirs(IN); os.makedirs(f"{OUT}/stranger")
    pc, r = PC(), Report(OUT, "Files, PC side and phone core")
    pc.start(); print(finish(start("pair", pc.code())).splitlines()[-1][:40]); me = pc.ask("status")["pc_id"]
    a, b, c = os.urandom(3_000_000), os.urandom(1), b""

    s = start("listen-old", me, "7"); until(pc_session := (lambda: pc.ask("status").get("session")), 10)
    pc.ask("send_files", paths=[doc(pc, "old.bin", a)])
    r.check("An older phone still gets its file over the session", "session file old.bin ok=true" in finish(s), s.lines()[-200:])

    s = start("listen", me, "600"); until(pc_session, 10)
    pc.ask("send_files", paths=[doc(pc, "a.bin", a), doc(pc, "b.bin", b), "/home/practice/Documents/not-there.bin", doc(pc, "empty.bin", c)])
    r.check("A newer phone is told that files wait", said(s, "waiting"), s.lines()[-200:])
    r.check("... and nothing is sent over the session", "session file" not in s.lines())
    f = finish(start("fetch", me, IN))
    r.check("Fetching brings every file, unchanged", got("a.bin") == a and got("b.bin") == b and got("empty.bin") == c, f[-300:])
    r.check("A file that is gone doesn't stop the others, and the PC says so", event(pc, "not-there.bin"), event(pc, "not-there.bin", 0))
    r.check("The PC ends it when nothing is left", f.rstrip().splitlines()[-1].strip() == "closed:", f.splitlines()[-1:])
    r.check("The PC shows no file on its way", until(lambda: not pc.transfers(), 3), pc.transfers())
    f = finish(start("fetch", me, IN), 20)
    r.check("Fetching with nothing waiting ends by itself", "closed:" in f and "done" not in f, f[-200:])

    pc.ask("send_files", paths=[doc(pc, "one.bin", a)]); f = start("fetch", me, IN); said(f, "done one.bin")
    pc.ask("send_files", paths=[doc(pc, "two.bin", b)])
    r.check("A file chosen meanwhile goes along", "done two.bin" in finish(f), f.lines()[-200:])

    pc.ask("send_files", paths=[doc(pc, "long.bin", size=BIG)]); f = start("fetch", me, IN); said(f, "moving")
    s.send_signal(signal.SIGKILL); s.wait(); time.sleep(3)
    r.check("The session ends, the file goes on", f.poll() is None and len(pc.transfers()) == 1, pc.transfers())
    f.send_signal(signal.SIGKILL); f.wait()
    r.check("The phone vanishes mid-way: the PC notices", until(lambda: not pc.transfers(), 45), pc.transfers())
    f = start("fetch", me, IN); ok = said(f, "moving long.bin", 15)
    r.check("... and offers the same file again when it's back", ok, f.lines()[-200:])
    ids = [t["id"] for t in pc.transfers()]; ans = pc.ask("cancel_transfer", id=ids[0]) if ids else {}
    out = finish(f, 20)
    r.check("Cancelled on the PC: the phone is told in plain words", ans.get("result") == "ok" and "failed long.bin: Cancelled on the PC" in out, out[-200:] or ans)
    f = finish(start("fetch", me, IN), 20)
    r.check("... and it isn't offered again", "long.bin" not in f, f[-200:])
    ans = pc.ask("cancel_transfer", id=99999)
    r.check("Cancelling something that is already over does no harm", ans.get("result") in ("ok", "error"), ans)

    s = start("listen", me, "600"); until(pc_session, 10)
    pc.ask("send_files", paths=["/home/practice/Documents/long.bin", doc(pc, "after.bin", a)]); said(s, "waiting")
    f = finish(start("fetch", me, IN, "cancel"), 40)
    r.check("Cancelled on the phone: it stops, the next file still comes", "failed long.bin: Cancelled" in f and "done after.bin" in f and got("after.bin") == a, f[-300:])
    r.check("... the PC says who cancelled", event(pc, "cancelled") and "Test client" in event(pc, "cancelled"), event(pc, "cancelled", 0))
    r.check("... and nothing half-finished is left", not os.listdir(f"{IN}/incoming") if os.path.isdir(f"{IN}/incoming") else True, os.path.isdir(f"{IN}/incoming") and os.listdir(f"{IN}/incoming"))

    with open(f"{OUT}/up.bin", "wb") as x: x.truncate(BIG)
    f = finish(start("upload", me, f"{OUT}/up.bin", "cancel"), 40); d = pc.path("Downloads/Homeport")
    r.check("Sending to the PC, cancelled on the phone", "failed up.bin: Cancelled" in f, f[-200:])
    r.check("... leaves nothing on the PC", until(lambda: not [n for n in os.listdir(d) if "up.bin" in n or n.endswith(".part")], 5), os.listdir(d))
    f = start("upload", me, f"{OUT}/up.bin"); said(f, "moving"); ids = [t["id"] for t in pc.transfers()]; ids and pc.ask("cancel_transfer", id=ids[0])
    r.check("Sending to the PC, cancelled on the PC", "failed up.bin: Cancelled on the PC" in finish(f, 30), f.lines()[-200:])
    r.check("... leaves nothing on the PC either", until(lambda: not [n for n in os.listdir(d) if "up.bin" in n or n.endswith(".part")], 5), os.listdir(d))

    # What went wrong in the first version although everything above was fine.
    s = start("listen", me, "600"); until(pc_session, 10); long = "/home/practice/Documents/long.bin"
    pc.ask("send_files", paths=[long, doc(pc, "later.bin", b)]); said(s, "waiting"); f = start("fetch", me, IN); said(f, "moving long.bin")
    f.send_signal(signal.SIGKILL); f.wait(); f = start("fetch", me, IN)   # Wi-Fi to mobile: the new connection is there before the old one is given up
    r.check("The phone comes back at once on another network: the file starts again right away", said(f, "moving long.bin", 8), f.lines()[-200:])
    f.send_signal(signal.SIGSTOP); time.sleep(3); ids = [t["id"] for t in pc.transfers()]; ids and pc.ask("cancel_transfer", id=ids[0])
    r.check("Cancelled on the PC while the phone doesn't answer: gone at once", until(lambda: not any(t["name"] == "long.bin" for t in pc.transfers()), 4), pc.transfers())
    f.send_signal(signal.SIGCONT); out = finish(f, 40)
    r.check("... the phone hears it and the next file still comes", "failed long.bin: Cancelled on the PC" in out and "done later.bin" in out, out[-300:])

    names = [f"n{i}.bin" for i in range(4)]; pc.ask("send_files", paths=[doc(pc, n, b) for n in names]); time.sleep(0.5)
    f = finish(start("fetch", me, IN, "one"), 20); time.sleep(3); f2 = finish(start("fetch", me, IN), 20)
    r.check("The phone leaves between two files: the rest still waits", "done n0.bin" in f and all(got(n) == b for n in names), (f + f2)[-300:])

    pc.ask("send_files", paths=[doc(pc, "full1.bin", a), doc(pc, "full2.bin", b)]); time.sleep(0.5); f = finish(start("fetch", me, "/proc/none"), 30)
    r.check("The phone can't save (full): it hears about every file", "failed full1.bin" in f and "failed full2.bin" in f, f[-300:])
    r.check("... the PC says so", event(pc, "full1.bin") and "phone couldn't save" in event(pc, "full1.bin"), event(pc, "full1.bin", 0))
    f = finish(start("fetch", me, IN), 20); r.check("... and they aren't offered for ever", "full" not in f, f[-200:])
    s.send_signal(signal.SIGKILL); s.wait(); until(lambda: not pc_session(), 60)

    s = start("listen-old", me, "25"); until(pc_session, 10); pc.ask("send_files", paths=[long, doc(pc, "old2.bin", a)])
    until(lambda: pc.transfers(), 8); time.sleep(1); ids = [t["id"] for t in pc.transfers()]; ids and pc.ask("cancel_transfer", id=ids[0])
    r.check("An older phone's file, cancelled on the PC: it stops and the next one comes", said(s, "session file old2.bin ok=true", 12) and "session file long.bin ok=false Cancelled on the PC" in s.lines(), s.lines()[-300:])
    finish(s, 40); until(lambda: not pc_session(), 20); s = start("listen-old", me, "12", "cancel"); until(pc_session, 10); pc.ask("send_files", paths=[long])
    r.check("A file over the session, cancelled on the phone", said(s, "session file long.bin ok=false Cancelled", 10), s.lines()[-200:])
    r.check("... the PC says who cancelled it", until(lambda: any("long.bin" in l["text"] and "cancelled" in l["text"].lower() and "Couldn't" not in l["text"] for l in pc.ask("status")["log"][-3:]), 6), [l["text"] for l in pc.ask("status")["log"][-3:]])
    finish(s, 30); until(lambda: not pc_session(), 20)

    with open(f"{OUT}/second.bin", "wb") as x: x.write(a)
    f = finish(start("upload-two", me, f"{OUT}/up.bin", f"{OUT}/second.bin"), 30); ms = next((int(l.split(" after ")[1].split()[0]) for l in f.splitlines() if l.startswith("failed second.bin: Cancelled")), None)
    r.check("Two files on their way to the PC: the waiting one can be cancelled at once", ms is not None and ms < 500, f[-200:])
    r.check("... and the PC never sees it", not any("second.bin" in l["text"] for l in pc.ask("status")["log"]), [l["text"] for l in pc.ask("status")["log"][-3:]])

    p = finish(start("pick", me, "6"), 20)
    r.check("The phone asks for a file: the PC's picker opens", until(lambda: any("Send to your phone" in w for w in pc.windows()), 6), pc.windows()[-5:])
    finish(start("pick", me, "4"), 20)
    r.check("... only one picker, however often it asks", sum("Send to your phone" in w for w in pc.windows()) == 1, pc.windows()[-5:])
    s = start("listen", me, "600"); until(pc_session, 10); pc.ask("send_files", paths=[]); time.sleep(3)
    r.check("... also when the PC's own window asks", sum("Send to your phone" in w for w in pc.windows()) == 1, pc.windows()[-5:])
    f = finish(start("fetch", me, IN, cwd=f"{OUT}/stranger"), 20)
    r.check("A phone that isn't paired gets nothing", "done" not in f and ("paired" in f or "Error" in f), f[-200:])
    pc.ask("send_files", paths=[long]); said(s, "waiting"); f = start("fetch", me, IN); said(f, "moving long.bin"); pc.run("pkill", "-9", "-x", "homeport"); out = finish(f, 70)
    r.check("The PC dies mid-way: the phone hears about the file first, then the end, in plain words", 0 <= out.find("failed long.bin: ") < out.find("closed: The connection to the PC was lost"), out[-300:])
    pc.shot(f"{OUT}/end-pc.png"); shutil.copy(f"{HOME}/log/homeport", f"{OUT}/pc.log")
    for n in os.listdir(OUT):
        if n == "up.bin": os.remove(f"{OUT}/{n}")
    return r.done()


sys.exit(main())
