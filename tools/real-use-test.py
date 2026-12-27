#!/usr/bin/env python3
"""Real use: a test phone controls a complete practice PC (tools/practice-pc.sh), and every check looks at what
really happened on the other side: the text in the editor, the bytes of the file.

  tools/practice-pc.sh build                         after every change
  tools/real-use-test.py emulator-5560 clipboard     one part (or several); without a name: all parts

Only for test devices: it refuses a real phone. Exit 0 if everything is ok. Pictures and the log: ~/.cache/homeport/practice/<serial>/
"""
import importlib, os, shutil, sys, traceback
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "practice"))
from kit import *

PARTS = ["clipboard", "files", "window", "jobs", "touch", "net"]


def main():
    if len(sys.argv) < 2: print(__doc__); return 2
    serial, parts = sys.argv[1], sys.argv[2:] or PARTS
    out = f"{BASE}/{serial}"; shutil.rmtree(out, ignore_errors=True); os.makedirs(out)
    pc, ph, r = PC(), None, Report(out, "Real use: " + ", ".join(parts))
    try:
        ph = Phone(serial, out)
        pc.start(); ph.install(); ph.pair(pc); ph.connect(pc, from_pairing=True)
        r.check("Pair and connect", True)
        for i, p in enumerate(parts):
            if i: ph.end(); ph.connect(pc)
            importlib.import_module(p).run(ph, pc, r)
    except Stop as e: r.check("The run", False, str(e))
    except Exception: r.check("The run", False, traceback.format_exc()[-900:])
    if ph:
        ph.shot("end"); pc.shot(f"{out}/end-pc.png")
        r.check("The app didn't crash", not ph.crashes(), ph.crashes()[:300])
        with open(f"{out}/app.log", "w") as f: f.write("\n".join(ph.applog()))
    shutil.copy(f"{HOME}/log/homeport", f"{out}/pc.log")
    return r.done()


sys.exit(main())
