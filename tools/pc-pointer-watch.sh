#!/bin/bash
# PC to PC: watches both real pointers while a person works the other PC through this PC's Homeport
# window (full screen), and says how far apart they are and how late the other PC's pointer follows.
# It only reads (KWin's pointer place on both PCs, the other PC's Homeport log for clicks); it moves nothing.
#   DUR=40 tools/pc-pointer-watch.sh      records DUR seconds, then prints the numbers
# Raw data: ~/.cache/homeport/pc-pointer/watch-here.txt, watch-there.txt, watch-clicks.txt
set -u
DUR=${DUR:-40}
SPARE_SSH=${SPARE_SSH:-"ssh -i $HOME/.ssh/sparepc_ed25519 -o ConnectTimeout=5 -o BatchMode=yes deck@192.168.1.230"}
W=$HOME/.cache/homeport/pc-pointer; mkdir -p "$W"

# Records the pointer for $1 seconds: lines "ms x y" (at most one per 10 ms), first line also "w h start".
REC='export XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus
tag="hpwatch$RANDOM$RANDOM"; js=/tmp/$tag.js
cat > $js <<JS
var last = 0;
workspace.cursorPosChanged.connect(function () { var n = Date.now(); if (n - last < 10) return; last = n;
  print("$tag " + n + " " + workspace.cursorPos.x + " " + workspace.cursorPos.y); });
print("$tag " + Date.now() + " " + workspace.cursorPos.x + " " + workspace.cursorPos.y + " " + workspace.virtualScreenSize.width + " " + workspace.virtualScreenSize.height + " start");
JS
t0=$(date "+%Y-%m-%d %H:%M:%S")
id=$(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$js" "$tag" 2>/dev/null)
qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null 2>&1; sleep "$DUR"
qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.stop >/dev/null 2>&1
qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$tag" >/dev/null 2>&1; rm -f $js
journalctl --user --since "$t0" --no-pager -o cat 2>/dev/null | grep -oE "$tag .*" | cut -d" " -f2-'

# How far the other PC's clock is ahead of this one (ms): the best of 5 tries.
off=$(for _ in 1 2 3 4 5; do a=$(date +%s%3N); r=$($SPARE_SSH date +%s%3N); b=$(date +%s%3N); echo "$((b-a)) $((r-(a+b)/2))"; done | sort -n | head -1)
echo "clocks: the other PC is ${off#* } ms ahead (measured within ${off%% *} ms)"
echo "recording $DUR s from $(date +%T)"
$SPARE_SSH "DUR=$DUR bash -s" <<<"$REC" > "$W/watch-there.txt" &
DUR=$DUR bash -c "$REC" > "$W/watch-here.txt"; wait
$SPARE_SSH "flatpak run --command=homeport io.github.ravenor907.Homeport devlog 2>/dev/null | tail -3000 | grep -E 'Button \{ code: 27[0-9], pressed: true'" > "$W/watch-clicks.txt" 2>/dev/null
echo "ended $(date +%T): $(wc -l < "$W/watch-here.txt") places here, $(wc -l < "$W/watch-there.txt") there"

python3 - "$W" "${off#* }" <<'EOF'
import sys, bisect, statistics, datetime
W, off = sys.argv[1], float(sys.argv[2])
def load(name, shift):
    rows, size = [], None
    for l in open(f"{W}/{name}"):
        p = l.split()
        if len(p) >= 3:
            try: rows.append((float(p[0]) - shift, float(p[1]), float(p[2])))
            except ValueError: continue
            if p[-1] == "start": size = (float(p[3]), float(p[4]))
    return sorted(rows), size
here, hs = load("watch-here.txt", 0); there, ts = load("watch-there.txt", off)
if not hs or not ts or len(here) < 5 or len(there) < 5:
    print(f"not enough movement recorded (here {len(here)}, there {len(there)}): nothing to compare"); sys.exit(1)
print(f"screens: this PC {hs[0]:.0f}x{hs[1]:.0f}, the other PC {ts[0]:.0f}x{ts[1]:.0f}")
ht = [r[0] for r in here]; tt = [r[0] for r in there]
def at(rows, times, t):                      # the last known place at time t
    i = bisect.bisect_right(times, t) - 1
    return rows[max(i, 0)][1:]
def want(t):                                 # where the other PC's pointer should be: this PC's place, scaled
    x, y = at(here, ht, t); return x / hs[0] * ts[0], y / hs[1] * ts[1]
def errs(lag):
    out = []
    for t, x, y in there[1:]:
        wx, wy = want(t - lag); out.append(((x - wx) ** 2 + (y - wy) ** 2) ** 0.5)
    return out
def pct(v, p): v = sorted(v); return v[min(len(v) - 1, int(len(v) * p))]
best = min(range(-200, 2001, 10), key=lambda lag: statistics.mean(errs(lag)))
for name, lag in (("as recorded", 0), (f"allowing for a delay of {best} ms (the best fit)", best)):
    e = errs(lag); print(f"while moving, {name}: apart by {statistics.median(e):.0f} px at the middle, {pct(e, 0.95):.0f} px at the worst 5 %, {max(e):.0f} px at most (other PC's pixels, {len(e)} places)")
# At rest: this PC's pointer still for 400 ms or more; where is the other PC's pointer then?
rest = []
for i in range(len(here) - 1):
    if here[i + 1][0] - here[i][0] >= 400:
        t = (here[i][0] + here[i + 1][0]) / 2; x, y = at(there, tt, t); wx, wy = want(t)
        rest.append((x - wx, y - wy, wx, wy))
if rest:
    d = [(a * a + b * b) ** 0.5 for a, b, _, _ in rest]
    print(f"at rest ({len(rest)} stops): apart by {statistics.median(d):.0f} px at the middle, {max(d):.0f} px at most")
    for a, b, wx, wy in rest[:12]: print(f"   stop at {wx:.0f},{wy:.0f} (other PC's pixels): its pointer is off by {a:+.0f} across, {b:+.0f} down")
else: print("at rest: the mouse never stood still for 400 ms")
for l in open(f"{W}/watch-clicks.txt"):
    try: t = datetime.datetime.fromisoformat(l.split()[0].replace("Z", "+00:00")).timestamp() * 1000 - off
    except Exception: continue
    if ht[0] <= t <= ht[-1] + 2000:
        x, y = at(there, tt, t); wx, wy = want(t)
        print(f"click at {datetime.datetime.fromtimestamp(t/1000).strftime('%T')}: mouse pointed at {wx:.0f},{wy:.0f}, the other PC's pointer was at {x:.0f},{y:.0f} (off by {x-wx:+.0f}, {y-wy:+.0f})")
EOF
