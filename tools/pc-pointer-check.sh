#!/bin/bash
# PC to PC: does the other PC's pointer go where this PC's mouse points?
#
#   tools/pc-pointer-check.sh host     the other PC alone: sends its pointer to known places with the
#                                      `view` test tool and reads from its KWin where it really went.
#                                      Moves only the other PC's pointer. No clicks.
#   tools/pc-pointer-check.sh window   the whole way, through this PC's Homeport window. The window must
#                                      already show the other PC full screen. It moves THIS PC's real
#                                      pointer for about 25 s (through the other PC's `view` tool and this
#                                      PC's own Homeport), so ask the owner first; no clicks, no keys.
#
# Needs: SSH to the other PC (SPARE_SSH, default the spare PC's key and address), both PCs paired both
# ways, and the `view` example built (VIEW, default the RAM build folder):
#   cargo build --release -p homeport-viewer --example view     (in the homeport-build box)
# Results: ~/.cache/homeport/pc-pointer/results.txt. Exit 0 only when every place is within LIMIT pixels.
set -u
cd "$(dirname "$0")/.."
MODE=${1:-host}
SPARE_SSH=${SPARE_SSH:-"ssh -i $HOME/.ssh/sparepc_ed25519 -o ConnectTimeout=5 -o BatchMode=yes deck@192.168.1.230"}
VIEW=${VIEW:-/tmp/homeport-build/pc-pointer/release/examples/view}
CONF=.var/app/io.github.ravenor907.Homeport/config/homeport/viewer     # each PC's own viewer identity
LIMIT=${LIMIT:-3}
# Places as "across,down" (0 to 1). Not the top middle (the window's menu tab sits there).
SPOTS=${SPOTS:-"0.5,0.5;0.25,0.25;0.75,0.25;0.25,0.75;0.9,0.9;0.1,0.6"}
W=$HOME/.cache/homeport/pc-pointer; mkdir -p "$W"; OUT=$W/results.txt; : > "$OUT"
res() { echo "$1" | tee -a "$OUT"; }

# Prints "x y w h": the real pointer place and the desktop size, from KWin. Runs here or on the other PC.
CURSOR_SH='export XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus
tag="hpcur$RANDOM$RANDOM"; js=/tmp/$tag.js
echo "print(\"$tag:\" + workspace.cursorPos.x + \" \" + workspace.cursorPos.y + \" \" + workspace.virtualScreenSize.width + \" \" + workspace.virtualScreenSize.height);" > $js
t0=$(date "+%Y-%m-%d %H:%M:%S")
id=$(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$js" "$tag" 2>/dev/null)
qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null 2>&1; sleep 0.7
qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.stop >/dev/null 2>&1
qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$tag" >/dev/null 2>&1; rm -f $js
journalctl --user --since "$t0" --no-pager -o cat 2>/dev/null | grep -m1 -oE "$tag:.*" | cut -d: -f2-'
here()  { bash -c "$CURSOR_SH"; }
there() { $SPARE_SSH bash -s <<<"$CURSOR_SH"; }
# off <across> <down> "<x y w h>": how many pixels the pointer is from the asked place, as "dx dy".
off() { set -- $1 $2 $3; [ -n "${6:-}" ] || { echo "? ?"; return; }
        python3 -c "import sys; fx,fy,x,y,w,h=map(float,sys.argv[1:]); print(round(x-fx*w), round(y-fy*h))" "$@"; }
within() { set -- $1; [ "$1" != "?" ] && [ "${1#-}" -le "$LIMIT" ] && [ "${2#-}" -le "$LIMIT" ]; }

fail=0
case "$MODE" in
host)
  id=$(grep -m1 -v '^$' "$HOME/$CONF/pcs.txt" | cut -f1); name=$(grep -m1 -v '^$' "$HOME/$CONF/pcs.txt" | cut -f2)
  [ -n "${PC_ID:-}" ] && id=$PC_ID
  [ -x "$VIEW" ] || { echo "The view tool isn't built ($VIEW)"; exit 2; }
  for spot in ${SPOTS//;/ }; do
    VIEWER_DIR="$HOME/$CONF" VIEWER_NAME="Main PC" NO_PADS=1 POINTER=$spot POINTER_MS=3500 timeout 20 "$VIEW" watch "$id" 6 > "$W/view.log" 2>&1 &
    sleep 4.2; got=$(there); wait
    d=$(off "${spot%,*}" "${spot#*,}" "$got")
    if within "$d"; then res "PC side ($name), pointer to $spot: ok (off by $d px; pointer x y, screen w h: $got)"
    else res "PC side ($name), pointer to $spot: FAIL (off by $d px; pointer x y, screen w h: ${got:-unknown})"; fail=1; fi
  done ;;
window)
  # The other PC's view tool puts THIS PC's pointer on each place of this screen; this PC's Homeport
  # window, showing the other PC full screen, passes it on; then both real pointers are read.
  main_id=$($SPARE_SSH "grep -m1 -v '^\$' ~/$CONF/pcs.txt | cut -f1")
  [ -n "$main_id" ] || { echo "The other PC doesn't know this PC (pair them first)"; exit 2; }
  $SPARE_SSH "test -x /tmp/hp-view2" || { echo "Copy the view tool to the other PC as /tmp/hp-view2 first"; exit 2; }
  n=0
  while read -r line; do
    case "$line" in "pointer to "*) ;; *) continue ;; esac
    set -- $line; fx=$3; fy=$4; n=$((n+1))
    sleep 1.0
    there > "$W/there.txt" & mine=$(here); wait; got=$(cat "$W/there.txt")
    [ "$n" = 2 ] && command -v spectacle >/dev/null && spectacle -b -n -f -o "$W/window.png" >/dev/null 2>&1 &
    dm=$(off "$fx" "$fy" "$mine"); d=$(off "$fx" "$fy" "$got")
    within "$dm" || { res "Window, place $fx,$fy: not checked: this PC's own pointer didn't go there (off by $dm px; $mine). Was the mouse touched?"; fail=1; continue; }
    if within "$d"; then res "Window, mouse at $fx,$fy of the picture: ok (the other PC's pointer is off by $d px; $got)"
    else res "Window, mouse at $fx,$fy of the picture: FAIL (the other PC's pointer is off by $d px; x y, screen w h: ${got:-unknown}; this PC's: $mine)"; fail=1; fi
  done < <($SPARE_SSH "VIEWER_DIR=\$HOME/$CONF VIEWER_NAME='Spare PC' NO_PADS=1 POINTER='$SPOTS' POINTER_MS=3200 timeout 40 /tmp/hp-view2 watch $main_id 24" 2>&1)
  [ "$n" -gt 0 ] || { res "Window: FAIL (the other PC's view tool never moved this PC's pointer)"; fail=1; }
  wait ;;
*) echo "host or window"; exit 2 ;;
esac
[ "$fail" = 0 ] && echo "PASSED ($MODE)" || echo "FAILED ($MODE); see $OUT"
exit $fail
