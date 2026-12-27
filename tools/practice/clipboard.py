"""Copy and paste between a test phone and the practice PC, checked in real programs."""
import threading, time
from kit import *

SHORT = "Hello from the phone"
MIXED = "Grüße 👋🏽 from Zoë\n\tline two: 100% \"quoted\" $HOME `x`\nhttps://example.com/a?b=1&c=ü#d"


def editor(pc, name="note.txt", text=""):
    """Opens a text file in KWrite, ready for typing."""
    pc.close("kwrite"); time.sleep(0.5); pc.run("bash", "-c", "rm -f ~/.*.kate-swp")
    with open(pc.path(name), "w") as f: f.write(text)
    pc.open("kwrite", f"/home/practice/{name}")
    until(lambda: "kwrite" in pc.run("ps", "-eo", "comm"), 10); time.sleep(2.5)
    return name


def terminal(pc, script):
    """Opens a terminal running `script`."""
    pc.close("konsole"); time.sleep(0.5)
    with open(pc.path("t.sh"), "w") as f: f.write(script)
    pc.open("konsole", "-e", "bash", "/home/practice/t.sh")
    until(lambda: "konsole" in pc.run("ps", "-eo", "comm"), 10); time.sleep(2.5)


def run(ph, pc, r):
    # ---- copied on the PC
    for name, text in (("a short text", "Copied on the PC 1"), ("emoji, line breaks and a link", MIXED), ("50,000 letters", "abcdefghi " * 5000)):
        pc.set_clip(text)
        r.check(f"PC to phone: {name}", until(lambda: ph.clip() == text, 5), f"{len(text)} letters")
    pc.set_clip("one"); pc.set_clip("two"); pc.set_clip("three")
    r.check("PC to phone: three copies in a row, the last one counts", until(lambda: ph.clip() == "three", 5), ph.clip())
    ph.set_clip("something else"); pc.set_clip("four"); until(lambda: ph.clip() == "four", 5); ph.set_clip("something else again")
    time.sleep(1); pc.set_clip("x"); pc.set_clip("four")
    r.check("PC to phone: the same text copied again", until(lambda: ph.clip() == "four", 5), ph.clip())
    big = "0123456789" * 7000
    pc.set_clip(big); said = ph.says("too long", 5)
    r.check("PC to phone: a text that is too long isn't lost in silence", ph.clip() == big or said, said or "nothing said")

    # ---- pasted from the phone
    f = editor(pc); ph.set_clip(SHORT); ph.card("Paste"); time.sleep(1.5); ph.ctrl("s"); time.sleep(1)
    r.check("Paste into an editor", (pc.read(f) or b"").decode().strip() == SHORT, repr((pc.read(f) or b"").decode()[:60]))
    f = editor(pc); ph.set_clip(MIXED); ph.card("Paste"); time.sleep(1.5); ph.ctrl("s"); time.sleep(1)
    r.check("Paste emoji, line breaks and a link", (pc.read(f) or b"").decode().strip() == MIXED, repr((pc.read(f) or b"").decode()[:60]))
    long = "abcdefghi " * 5000
    f = editor(pc); ph.set_clip(long); ph.card("Paste"); time.sleep(3); ph.ctrl("s"); time.sleep(1.5)
    r.check("Paste 50,000 letters", len((pc.read(f) or b"").decode().strip()) == len(long.strip()), f"{len(pc.read(f) or b'')} arrived")
    pc.close("kwrite"); f = editor(pc); ph.set_clip("0123456789" * 7000); ph.card("Paste"); said = ph.says("too long", 5)
    r.check("Paste a text that is too long: the phone says so and nothing wrong is typed", said and not pc.read(f), said or "nothing said")
    pc.close("kwrite")
    terminal(pc, "read -r x; echo \"$x\" > /home/practice/pasted.txt; sleep 60")
    ph.set_clip("echo from the phone"); ph.card("Paste"); time.sleep(1.2); ph.sh("input keyevent 66"); time.sleep(1.2)
    got = (pc.read("pasted.txt") or b"").decode().strip(); ph.shot("paste-terminal")
    r.check("Paste into a terminal", got == "echo from the phone", repr(got))
    pc.close("konsole")

    # ---- the Copy button
    f = editor(pc, text="Select me in the editor"); ph.ctrl("a"); ph.set_clip("old"); ph.card("Copy"); said = ph.says("copied", 5)
    r.check("Copy button: selected text reaches the phone", until(lambda: (ph.clip() or "").strip() == "Select me in the editor", 4), repr(ph.clip()))
    r.check("Copy button: the phone says it's copied", said, said)
    time.sleep(4); editor(pc, "empty.txt"); ph.set_clip("old"); ph.card("Copy"); said = ph.toasts(4)
    r.check("Copy button with nothing selected: doesn't claim it copied", not any(t.startswith("Copied") for t in said) and said, said)
    pc.close("kwrite")
    words = "for i in $(seq 60); do echo 'wordone wordtwo wordthree wordfour wordfive wordsix wordseven wordeight'; done; "
    terminal(pc, words + "while :; do echo x >> /home/practice/alive.txt; sleep 0.5; done")
    alive = lambda: len(pc.read("alive.txt") or b"")
    ph.set_clip("old"); ph.card("Copy"); time.sleep(2); n1 = alive(); time.sleep(2); n2 = alive()
    r.check("Copy button in a terminal doesn't stop the running program", n2 > n1 > 0, f"{n1} then {n2} bytes")
    ph.sh(f"input tap {ph.w // 2} {ph.h // 3}; input tap {ph.w // 2} {ph.h // 3}"); time.sleep(1); ph.card("Copy")
    got = until(lambda: (ph.clip() or "").startswith("word"), 4); n1 = alive(); time.sleep(2)
    r.check("Copy button in a terminal: a double-tapped word reaches the phone", got and alive() > n1, repr(ph.clip()))
    pc.close("konsole")

    # ---- across a reconnect
    ph.end(); time.sleep(1); ph.set_clip("copied while disconnected"); ph.connect(pc)
    r.check("Copied on the phone while away, then connect: it's on the PC", until(lambda: pc.clip() == "copied while disconnected", 5), repr(pc.clip()[:50]))
    pc.set_clip("right after connecting")
    r.check("PC to phone right after reconnecting", until(lambda: ph.clip() == "right after connecting", 5), repr(ph.clip()))

    f = editor(pc, "big.txt", "long " * 14_000); ph.ctrl("a"); ph.card("Copy"); said = ph.toasts(4)
    r.check("Copy button with far too much selected: only the real reason is said", any("too long" in t for t in said) and not any("Nothing new" in t for t in said), said)

    # ---- the PC's clipboard service is missing (as on 2026-12-21)
    f = editor(pc); pc.set_clip("OLD TEXT ON THE PC"); ph.end(); pc.run("pkill", "-x", "plasmashell"); time.sleep(2)
    # It says so while it connects, for three seconds, so somebody has to look from the start.
    m = pc.mark(); seen = []; look = threading.Thread(target=lambda: seen.extend(ph.toasts(20, stop="clipboard"))); look.start(); ph.connect(pc); look.join(); said = next((t for t in seen if "clipboard" in t), "")
    off = "Clipboard sharing is off" in pc.since(m)
    r.check("Clipboard service missing: the phone says so", off and said, said or "nothing said")
    ph.set_clip("new from the phone"); ph.card("Paste"); time.sleep(1.5); ph.ctrl("s"); time.sleep(1)
    r.check("Clipboard service missing: Paste never types the PC's old text instead", b"OLD TEXT" not in (pc.read(f) or b""), repr(pc.read(f)))
    pc.close("kwrite"); pc.open("plasmashell"); until(lambda: "org.kde.klipper" in pc.run("busctl", "--user", "list"), 20); time.sleep(3)
    f = editor(pc); pc.set_clip("OLD TEXT ON THE PC"); time.sleep(6); ph.set_clip("newer from the phone"); ph.card("Paste"); time.sleep(1.5); ph.ctrl("s"); time.sleep(1)
    r.check("Clipboard service back: Paste puts in the phone's text, not the PC's old one", b"newer from the phone" in (pc.read(f) or b""), repr(pc.read(f)))
    pc.close("kwrite"); pc.set_clip("back again")
    r.check("Clipboard service back: copying works again without reconnecting", until(lambda: ph.clip() == "back again", 12), repr(ph.clip()))
