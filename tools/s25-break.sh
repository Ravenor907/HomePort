#!/bin/bash
# Ask the owner for express consent before EVERY run (test-devices skill, s25.md).
# One-go break test of the HomePort phone app on the S25, using the .dev test copy (removed afterwards)
# and a test PC (test picture, input only logged). Works with the phone upright or sideways.
# Never changes the S25's volume or settings; stops the moment another app comes to the front.
# Wake check: the test PC is switched off, the phone's Wake PC must send magic packets for this PC's
# network card (caught on ports 7/9; needs net.ipv4.ip_unprivileged_port_start<=7), then it comes back.
set -u
cd "$(dirname "$0")/.."
A=$HOME/Android/platform-tools/adb
# TARGET=s8 runs the same test on Claude's own test phone (no consent needed, no hands-off notice).
TARGET=${TARGET:-s25}
if [ "$TARGET" = s8 ]; then S=988e97324833353158; H=true; else
S=$($A devices -l | awk '/SM_S938U/ && /adb-tls-connect/ {print $1; exit}'); H=$HOME/.local/bin/s25-hands-off; fi
PKG=app.homeport.dev
W=$HOME/.cache/homeport/break-$TARGET
T=$W/testpc
OUT=$W/results.txt
[ -n "$S" ] || { echo "The S25 isn't connected over Wi-Fi debugging"; exit 1; }
if [ "$TARGET" = s8 ]; then
  PATH=$HOME/.local/bin:$PATH s8 who | grep -q '^free' || { echo "The S8 is in use by another session"; exit 3; }
  claude-station activity list 2>/dev/null | grep -qi 'device:s8' && { echo "Another session announced it is using the S8"; exit 3; }
  PATH=$HOME/.local/bin:$PATH s8 claim "HomePort break test" >/dev/null
fi
mkdir -p "$W"; : > "$OUT"
sh_() { $A -s "$S" shell "$@"; }
note() { S25_KEEP_SOUND=1 $H note "$1" >/dev/null 2>&1; echo "$(date +%T) $1"; }
res() { echo "$1" | tee -a "$OUT"; }
focus() { sh_ dumpsys window | grep -m1 mCurrentFocus; }
host_pid=""; listen_pid=""; guard=""
finish() {
  case "$1" in FAIL*) sh_ screencap -p /sdcard/hp.png && $A -s "$S" pull /sdcard/hp.png "$W/failure.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png; echo "Screenshot: $W/failure.png";; esac
  if [ "$TARGET" = s25 ]; then sh_ am start -n com.anthropic.claude/.mainactivity.MainActivity >/dev/null 2>&1; S25_KEEP_SOUND=1 $H off >/dev/null 2>&1
  else sh_ input keyevent KEYCODE_HOME >/dev/null 2>&1; PATH=$HOME/.local/bin:$PATH s8 release >/dev/null 2>&1; fi
  [ -n "$guard" ] && kill "$guard" 2>/dev/null
  sh_ pm uninstall $PKG >/dev/null 2>&1
  [ -n "$host_pid" ] && kill -9 "$host_pid" 2>/dev/null
  [ -n "$listen_pid" ] && kill "$listen_pid" 2>/dev/null
  sh_ rm -f /sdcard/hp.xml >/dev/null 2>&1
  echo "$(date +%T) END: $1"; echo "== Results"; cat "$OUT"
  if [ "$1" = "break test done" ] && ! grep -q FAIL "$OUT" && [ -z "$(git status --porcelain --untracked-files=no)" ]; then
    mkdir -p "$HOME/.cache/homeport/checked"; echo "$(date -Is) break test passed on $TARGET" > "$HOME/.cache/homeport/checked/$(git rev-parse HEAD)"; echo "Recorded a pass for $(git rev-parse --short HEAD)"; fi
  exit 0
}
mine() { [ "$TARGET" = s25 ] && $H released 2>/dev/null | grep -qi yes && finish "stopped: you took the phone back"; focus | grep -q "$PKG" && return 0; sleep 0.7; focus | grep -q "$PKG" || finish "stopped: another app was in front ($(focus | grep -oE '[a-z][a-z0-9.]+/' | head -1))"; }
pos() {
  local t; t=$(printf '%s' "$1" | sed 's/[][\\.*^$()+?{}|]/\\&/g')
  local attr='(text|content-desc)="'"$t"'"'; [ "${2:-}" = -c ] && attr='class="'"$t"'"'
  sh_ "uiautomator dump /sdcard/hp.xml >/dev/null 2>&1; grep -oE '<node [^>]*>' /sdcard/hp.xml" | grep -E "$attr" | head -1 |
    grep -oE 'bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | grep -oE '[0-9]+' | tr '\n' ' ' | awk '{if (NF==4) print int(($1+$3)/2), int(($2+$4)/2)}'
}
tapon() { local p; mine; p=$(pos "$@"); [ -n "$p" ] || return 1; sh_ input tap $p; }
# Taps $1 until $2 shows (a tap can be lost while a screen is still starting).
go() { local i; for i in 1 2 3 4 5 6; do tapon "$1"; for _ in 1 2 3 4; do [ -n "$(pos "$2")" ] && return 0; sleep 0.5; done; done; finish "FAIL: '$1' didn't lead to '$2'"; }
# Presses $1 and holds it for 3.3 s (hold-to-confirm buttons).
hold() { local p; mine; p=$(pos "$1"); [ -n "$p" ] || finish "FAIL: couldn't find '$1' on the screen"; sh_ input swipe $p $p 3300; }
need() { local i; for i in 1 2 3 4 5 6 7 8 9 10; do tapon "$@" && return 0; sleep 0.5; done; finish "FAIL: couldn't find '$1' on the screen"; }
waitfor() { for _ in $(seq 1 "$2"); do [ -n "$(pos "$1")" ] && return 0; mine; sleep 1; done; return 1; }
mark() { wc -l < "$T/host.log"; }
since() { tail -n +"$1" "$T/host.log"; }
start_host() {
  HOME="$T/home" HOMEPORT_TEST_PATTERN=1 HOMEPORT_NO_TRAY=1 RUST_LOG=info setsid "$HOST_BIN" run >> "$T/host.log" 2>&1 < /dev/null &
  host_pid=$!
  for _ in $(seq 1 30); do grep -q 'waiting for phones' "$T/host.log" && return 0; sleep 0.5; done; return 1
}
stop_host() { kill -9 "$host_pid" 2>/dev/null; host_pid=""; }
upright() { sh_ dumpsys window displays | grep -m1 -oE 'cur=[0-9]+x[0-9]+' | awk -F'[=x]' '{exit !($2<$3)}'; }
screen_wh() { sh_ dumpsys window displays | grep -m1 -oE 'cur=[0-9]+x[0-9]+' | cut -d= -f2 | tr x ' '; }
# Taps a spot on the PC picture and counts the clicks the test PC got.
clicks() { local n; n=$(mark); mine; for _ in $(seq 1 "$3"); do sh_ input tap "$1" "$2"; done; sleep 1.5
  since "$n" | grep -c 'Button { code: 272, pressed: true }'; }
panel_open() { [ -n "$(pos "End Session (hold)")" ] && return 0; need "Controls"; sleep 0.8; }

# ---- prepared off the phone (built from this exact commit) ----
export CARGO_TARGET_DIR=$HOME/.cache/homeport/target-s25
distrobox enter homeport-build -- sh -c "cd '$PWD' && CARGO_TARGET_DIR='$CARGO_TARGET_DIR' ~/.cargo/bin/cargo build --release -q -j16 -p homeport-host" || { echo "the test PC program didn't build"; exit 1; }
HOST_BIN=$CARGO_TARGET_DIR/release/homeport
tools/build-android.sh >/dev/null && (cd android && JAVA_HOME=$HOME/.local/share/homeport-toolchain/jdk ANDROID_HOME=$HOME/.local/share/homeport-toolchain/android-sdk ./gradlew :app:assembleDebug -q --console=plain) || { echo "the test copy didn't build"; exit 1; }
rm -rf "$T"; mkdir -p "$T/home/.config/homeport"; : > "$T/host.log"
printf '{"name":"Break Test PC","accept_connections":true,"use_relays":true,"notifications":false,"max_kbps":40000,"auto_update":false}\n' > "$T/home/.config/homeport/settings.json"
mac=$(cat /sys/class/net/enp8s0/address | tr -d ':')
python3 -c '
import socket,select,sys,time
socks=[]
for p in (7,9):
    s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind(("0.0.0.0",p)); socks.append(s)
out=open(sys.argv[1],"a",buffering=1)
while True:
    for s in select.select(socks,[],[])[0]:
        d,a=s.recvfrom(2048); out.write("%s %s %d %s\n"%(time.strftime("%T"),a[0],s.getsockname()[1],d.hex()))
' "$W/wake.log" & listen_pid=$!
: > "$W/wake.log"; sleep 0.5; kill -0 $listen_pid 2>/dev/null || { echo "can't listen on ports 7/9 (run: sudo sysctl net.ipv4.ip_unprivileged_port_start=7)"; exit 1; }
start_host || { echo "the test PC didn't start"; exit 1; }
code=$(HOME="$T/home" timeout 10 "$HOST_BIN" pair 2>&1 | grep -oE 'homeport1:[^ ]+')
[ -n "$code" ] || finish "FAIL: no pairing code"
$A -s "$S" install -r android/app/build/outputs/apk/debug/app-debug.apk >/dev/null || finish "FAIL: install"

# ---- on the phone, in one go ----
S25_KEEP_SOUND=1 $H on "Claude" "HomePort break test (test copy)" 6 >/dev/null 2>&1
note "Break test 1 of 8: opening the test copy and pairing"
[ "$TARGET" = s8 ] && { sh_ input keyevent KEYCODE_WAKEUP; sh_ wm dismiss-keyguard >/dev/null 2>&1; sleep 0.5; }
sh_ am start -W -n $PKG/app.homeport.MainActivity >/dev/null 2>&1
for _ in 1 2 3 4 5 6 7 8 9 10; do focus | grep -q "$PKG" && break; sleep 0.5; done
[ "$TARGET" = s25 ] && { S25_KEEP_SOUND=1 $H guard $PKG >/dev/null 2>&1 & guard=$!; }
mine
go "Add your PC" "Type the code instead"
go "Type the code instead" "Pairing code"
need android.widget.EditText -c; sleep 0.5
mine; sh_ input text "$code"; sleep 0.5
mine; sh_ input keyevent KEYCODE_ENTER
waitfor "Connect now" 25 || finish "FAIL: pairing didn't finish"
need "Connect now"
for _ in $(seq 1 20); do grep -q ' connected\.' "$T/host.log" && break; mine; sleep 1; done
sleep 2; tapon "Got it" && sleep 0.8
res "Pair and connect: ok ($(upright && echo upright || echo sideways))"

# Upright: the controls card starts collapsed, hides 10 s after the last touch on it, and the lock keeps it open.
if upright; then
  gone() { [ -z "$(pos "End Session (hold)")" ]; }
  if gone && [ -n "$(pos "Controls")" ]; then res "Upright card starts collapsed: ok"; else res "Upright card starts collapsed: FAIL"; fi
  need "Controls"; sleep 1
  [ -z "$(pos "End Session (hold)")" ] && res "Tapping the slim bar opens the card: FAIL" || res "Tapping the slim bar opens the card: ok"
  t0=$(date +%s); while [ $(( $(date +%s) - t0 )) -lt 3 ]; do sleep 0.5; done
  { tapon "Trackpad" || tapon "Touch" || tapon "Trackpad" || tapon "Touch"; }; t1=$(date +%s)                      # a tap on a card button (about 5-6 s after opening) restarts the 10 s
  while [ $(( $(date +%s) - t1 )) -lt 6 ]; do sleep 0.5; done
  [ -n "$(pos "End Session (hold)")" ] && res "Card still open 7 s after a button tap, 13 s after opening (the tap restarted the timer): ok" || res "Card still open after a button tap: FAIL (closed early)"
  while ! gone && [ $(( $(date +%s) - t1 )) -lt 25 ]; do sleep 0.5; done
  d=$(( $(date +%s) - t1 )); gone && [ $d -ge 9 ] && [ $d -le 14 ] && res "Card hides ${d} s after the last touch (10 s expected): ok" || res "Card hides after the last touch: FAIL (${d} s)"
  need "Controls"; sleep 1
  tapon "Keep controls open"; t2=$(date +%s); sleep 15
  [ -n "$(pos "End Session (hold)")" ] && res "Locked: card still open after 15 s: ok" || res "Locked: card still open after 15 s: FAIL"
  tapon "Keep controls open"; t3=$(date +%s)
  while ! gone && [ $(( $(date +%s) - t3 )) -lt 25 ]; do sleep 0.5; done
  d=$(( $(date +%s) - t3 )); gone && [ $d -le 14 ] && res "Unlocked: card hides ${d} s later: ok" || res "Unlocked: card hides: FAIL (${d} s)"
else res "Upright card auto-hide: not run (phone sideways)"; fi

read SW SH <<<"$(screen_wh)"
if upright; then px=$((SW/2)); py=$((SW*9/32)); else px=$((SW/2)); py=$((SH/2)); fi

sh_ screencap -p /sdcard/hp.png && $A -s "$S" pull /sdcard/hp.png "$W/session.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png
note "Break test 2 of 8: 20 fast taps"
n=$(clicks $px $py 20); [ "$n" -ge 20 ] && res "20 fast taps on the picture: ok ($n clicks)" || res "20 fast taps on the picture: FAIL (only $n clicks)"

note "Break test 3 of 8: touchpad and mode switching"
if upright; then n=$(clicks $px $((SH*85/100)) 3); [ "$n" -ge 3 ] && res "Upright touchpad taps: ok ($n)" || res "Upright touchpad taps: FAIL ($n of 3)"; fi
panel_open
for _ in 1 2 3 4 5 6; do tapon "Trackpad" || tapon "Touch"; sleep 0.3; done
upright || { tapon "Close"; sleep 0.6; }
n=$(clicks $px $py 2); [ "$n" -ge 2 ] && res "Tap after switching modes 6 times: ok" || res "Tap after switching modes 6 times: FAIL ($n of 2)"

if ! upright; then
  note "Break test 4 of 8: opening and closing the panel 6 times"
  ok=0; for _ in 1 2 3 4 5 6; do tapon "Controls" && sleep 0.5 && [ -n "$(pos "End Session (hold)")" ] && tapon "Close" && sleep 0.5 && ok=$((ok+1)); done
  [ $ok = 6 ] && res "Panel open/close x6: ok" || res "Panel open/close x6: FAIL ($ok of 6)"
else res "Panel open/close: not run (phone upright; the panel is always shown)"; fi

note "Break test 5 of 8: typing"
panel_open; need "Keyboard"; sleep 1
m=$(mark); mine; sh_ input text "break%stest"; sleep 1.5
[ -n "$(pos "Typed: break test")" ] && res "Typed strip shows the text: ok" || res "Typed strip shows the text: FAIL"
k=$(since "$m" | grep -cE 'test input: (Text|Key)'); [ "$k" -gt 0 ] && res "Typing reached the PC: ok ($k key events)" || res "Typing reached the PC: FAIL"
sh_ screencap -p /sdcard/hp.png && $A -s "$S" pull /sdcard/hp.png "$W/typing.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png
tapon "Hide"; sleep 1

note "Break test 6 of 8: the PC disappears and comes back"
stop_host
ok=""; for i in $(seq 1 40); do [ -n "$(pos "Try again")" ] && { ok=1; break; }; [ $((i % 3)) = 0 ] && note "Waiting for the app to notice the PC is gone ($i s)"; mine; sleep 1; done
sh_ screencap -p /sdcard/hp.png && $A -s "$S" pull /sdcard/hp.png "$W/disconnected.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png
[ -n "$ok" ] && res "PC gone: the app says so within ${i} s: ok" || res "PC gone: FAIL (no 'Try again' after 40 s)"
start_host; m=$(mark)
tapon "Try again"
for i in $(seq 1 25); do since "$m" | grep -q ' connected\.' && break; mine; sleep 1; done
since "$m" | grep -q ' connected\.' && res "Try again reconnects: ok (${i} s)" || res "Try again reconnects: FAIL"
sleep 2; n=$(clicks $px $py 2); [ "$n" -ge 2 ] && res "Taps after reconnecting: ok" || res "Taps after reconnecting: FAIL ($n of 2)"

note "Break test 7 of 8: End Session and reconnect"
panel_open; hold "End Session (hold)"; sleep 1.5
m=$(mark); need "Break Test PC"
for i in $(seq 1 25); do since "$m" | grep -q ' connected\.' && break; mine; sleep 1; done
since "$m" | grep -q ' connected\.' && res "End Session, then reconnect from the list: ok" || res "End Session, then reconnect: FAIL"
sleep 2; panel_open; hold "End Session (hold)"; sleep 1.5

note "Break test 8 of 8: hold the icon to wake (test PC switched off)"
stop_host
ok=""; for i in $(seq 1 30); do [ -n "$(pos "Asleep or off")" ] && { ok=1; break; }; mine; sleep 1; done
[ -n "$ok" ] && res "Card shows the PC as asleep within ${i} s: ok" || res "Card shows the PC as asleep: FAIL"
sh_ screencap -p /sdcard/hp.png && $A -s "$S" pull /sdcard/hp.png "$W/card-asleep.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png
ic=$(pos "Wake PC (hold)")
if [ -n "$ic" ]; then
  : > "$W/wake.log"; mine; sh_ input swipe $ic $ic 1000; sleep 2
  [ "$(grep -c "ffffffffffff$mac" "$W/wake.log")" = 0 ] && res "A 1 s hold sends nothing: ok" || res "A 1 s hold sends nothing: FAIL (it woke the PC)"
  : > "$W/wake.log"; mine; t0=$(date +%s.%N); sh_ input swipe $ic $ic 3300
  for i in $(seq 1 20); do grep -q "ffffffffffff$mac" "$W/wake.log" && break; sleep 0.25; done
  t1=$(date +%s.%N); w=$(grep -c "ffffffffffff$mac" "$W/wake.log")
  [ "$w" -gt 0 ] && res "A 3 s hold sends the wake signal: ok ($w packets, first $(awk "BEGIN{printf \"%.1f\", $t1-$t0-3.3}") s after the hold)" || res "A 3 s hold: FAIL (no wake signal for $mac)"
  sleep 4; w2=$(grep -c "ffffffffffff$mac" "$W/wake.log"); [ "$w2" -gt "$w" ] && res "Resent while waiting: ok ($w2 packets after 4 s)" || res "Resent while waiting: FAIL"
  m=$(mark); start_host
  for i in $(seq 1 30); do since "$m" | grep -q ' connected\.' && break; mine; sleep 1; done
  since "$m" | grep -q ' connected\.' && res "When the PC came back the app connected by itself: ok (${i} s)" || res "After waking, the app connected by itself: FAIL"
  sleep 2; panel_open; hold "End Session (hold)"; sleep 2
  ok=""; for i in $(seq 1 25); do [ -n "$(pos "Online")" ] && { ok=1; break; }; mine; sleep 1; done
  [ -n "$ok" ] && res "Card shows Online: ok" || res "Card shows Online: FAIL"
else res "Hold to wake: FAIL (no wake icon on the card)"; fi

finish "break test done"
