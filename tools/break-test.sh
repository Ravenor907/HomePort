#!/bin/bash
# The Homeport break test: drives the phone app on a device or an emulator against a test PC (test picture,
# input only logged, so the real desktop is never touched) and checks everything a person would do.
#
#   TARGET=s8  tools/break-test.sh          Claude's test phone (Android 9)          = tools/device-check.sh
#   TARGET=tab TAB_PATTERN=... tools/break-test.sh   the shared tablet (Android 14), over Wi-Fi
#   TARGET=s25 S25_CONSENT=yes tools/break-test.sh   the owner's phone: ask for a yes before EVERY run
#   TARGET=emu tools/break-test.sh          an emulator on this PC shaped like the S25, no phone needed
#   SIDEWAYS=1 TARGET=s8|tab|emu tools/break-test.sh the same with the device turned sideways (put back afterwards)
#   ONLY=home TARGET=emu tools/break-test.sh   just the home screen checks (about 2 minutes); no pass is recorded
#   REAL_PC=1 TARGET=s8|emu tools/break-test.sh   also checks THIS PC's installed Homeport at the end: the
#       automatic keyboard through KDE, a real click and real typing. It opens a full-screen terminal on
#       the desktop for about 20 s and types only into that; ask the owner first.
#
# emu: the virtual device homeport-s25 (x86_64, with the owner's S25 Ultra's screen: 1440 x 3120, density 680,
# text size 0.9), emulator-5586. It draws on the RX 9060 XT when this PC has one, else as the emulator picks. The
# script creates it when missing, in RAM under /tmp/homeport-emu/, starts it without a window or sound,
# and stops it at the end only if it started it. It uses the emulator program in the Homeport toolchain and
# the Android 14 image under ~/ci/android-sdk (another SDK folder: HOMEPORT_EMU_SDK); it downloads nothing.
# Only one emulator run at a time: a second one exits 3.
# What an emulator cannot do is listed in the results as "not checked (emulator)".
#
# It installs the test copy (app.homeport.dev) beside any real Homeport, and removes it afterwards.
# Exit: 0 passed, 1 failed (evidence in ~/.cache/homeport/break-<target>/), 3 device busy or the
# person took the device back. A pass is recorded for the commit (the release gate reads it).
# The wake check (not on the emulator) needs UDP 7 and 9 open on this PC for the run:
#   sudo sysctl net.ipv4.ip_unprivileged_port_start=7; sudo firewall-cmd --add-port=7/udp --add-port=9/udp
#   (ufw: sudo ufw allow from <LAN>/24 to any port 7,9 proto udp, removed again afterwards)
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.local/bin:$PATH"
unset LISTEN_FDS LISTEN_PID LISTEN_FDNAMES LISTEN_PIDFDID
A=$HOME/Android/platform-tools/adb
PKG=app.homeport.dev
TARGET=${TARGET:-}
H=true            # the S25's hands-off tool; a no-op elsewhere
case "$TARGET" in
  s8)  S=988e97324833353158; TOOL=s8; DEVNAME=S8 ;;
  tab) sh "$HOME/.local/bin/adb-keep" >/dev/null 2>&1; S=$(cat "$HOME/.cache/adb-keep/tab.addr" 2>/dev/null); TOOL=tab; DEVNAME=tablet ;;
  s25) [ "${S25_CONSENT:-}" = yes ] || { echo "The S25 run needs the owner's yes for THIS run (S25_CONSENT=yes). Helpers never use the S25."; exit 2; }
       S=$($A devices -l | awk '/SM_S938U/ && /adb-tls-connect/ {print $1; exit}'); TOOL=""; DEVNAME=S25; H=$HOME/.local/bin/s25-hands-off ;;
  emu) S=emulator-5586; TOOL=""; DEVNAME=emulator ;;
  *)   echo "Say which device: TARGET=s8, TARGET=tab, TARGET=emu, or TARGET=s25 with S25_CONSENT=yes"; exit 2 ;;
esac
# The emulator is started later, after the build.
[ "$TARGET" = emu ] || { [ -n "${S:-}" ] && [ "$($A -s "$S" get-state 2>/dev/null)" = device ]; } || { echo "The $DEVNAME isn't reachable over adb"; exit 3; }
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"
EMU_AVD=homeport-s25
EMU_W=1440 EMU_H=3120 EMU_DPI=680 EMU_FONT=0.9   # read from the owner's S25 Ultra on 2026-12-25
EMU_DIR=/tmp/homeport-emu            # the emulator's device and temporary files, all in RAM (check.sh leaves it alone)
EMU_SDK=${HOMEPORT_EMU_SDK:-$HOME/ci/android-sdk}
EMU_IMG=${HOMEPORT_EMU_IMG:-system-images/android-34/google_apis/x86_64}
ABI=arm64-v8a; [ "$TARGET" = emu ] && ABI=x86_64
W=$HOME/.cache/homeport/break-$TARGET
T=$W/testpc
OUT=$W/results.txt
BUILD=/tmp/homeport-break-build      # shared compile cache; each device gets its own copy of the app sources
SRC=$BUILD/src-$TARGET
# One emulator run at a time, locked before anything of an earlier or running run is touched. Programs that may
# outlive this script are started with 9>&- so they never hold the lock.
if [ "$TARGET" = emu ]; then
  mkdir -p "$HOME/.cache/homeport"; exec 9>> "$HOME/.cache/homeport/break-emu.lock"
  flock -n 9 || { echo "Another emulator run is going; not starting"; exit 3; }
  $A start-server >/dev/null 2>&1 9>&-
fi
mkdir -p "$W"; rm -f "$W"/*.png "$W"/crash.txt "$W"/stop "$W"/emulator.log; : > "$OUT"

sh_()   { $A -s "$S" shell "$@"; }
say()   { echo "$(date +%T) $*"; }
note()  { [ "$TARGET" = s25 ] && S25_KEEP_SOUND=1 $H note "$1" >/dev/null 2>&1; say "$1"; }
res()   { echo "$1" | tee -a "$OUT"; }
ok()    { res "$1: ok${2:+ ($2)}"; }
bad()   { res "$1: FAIL${2:+ ($2)}"; }
# A check an emulator cannot run is listed with its reason, never as ok and never left out.
noemu() { res "$1: not checked (emulator) because $2"; }
check() { if [ "$1" = 0 ]; then ok "$2" "${3:-}"; else bad "$2" "${4:-${3:-}}"; fi; }   # check <status> <name> [detail-ok] [detail-fail]
focus() { sh_ dumpsys window 2>/dev/null | grep -m1 mCurrentFocus; }
shot()  { sh_ screencap -p /sdcard/hp.png >/dev/null 2>&1 && $A -s "$S" pull /sdcard/hp.png "$W/$1.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png; }
crash() { sh_ logcat -d -b crash -t "'$crash_since'" 2>/dev/null | grep -A40 "Process: $PKG" > "$W/crash.txt"; [ -s "$W/crash.txt" ] || { rm -f "$W/crash.txt"; return 1; }
          grep -m1 -E 'Caused by' "$W/crash.txt" || grep -m1 -E 'Exception|Error' "$W/crash.txt"; }

kpid=""; real_before=""; HP="env XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland flatpak run --command=homeport io.github.ravenor907.Homeport"
REAL_LOG=$HOME/.var/app/io.github.ravenor907.Homeport/.local/state/homeport/dev.log   # this PC's own Homeport writes here
rot0=""; host_pid=""; listen_pid=""; guard=""; act=""; zen0=""; asleep0=""; on_device=""; crash_since=""; CLEANED=""; emu_pid=""; MAIN=$BASHPID
cleanup() {
  [ -n "$CLEANED" ] && return; CLEANED=1
  if [ -n "$on_device" ]; then
    if [ "$TARGET" = s25 ]; then
      [ -n "$zen0" ] && { if [ "$zen0" = 0 ]; then sh_ cmd notification set_dnd off; else sh_ settings put global zen_mode "$zen0"; fi; } >/dev/null 2>&1
      # Back to the Claude app only if the test copy is still in front (never over something the owner opened).
      focus | grep -q "$PKG" && sh_ am start -n com.anthropic.claude/.mainactivity.MainActivity >/dev/null 2>&1
      S25_KEEP_SOUND=1 $H off >/dev/null 2>&1
    else
      sh_ input keyevent KEYCODE_HOME >/dev/null 2>&1
      [ -n "$rot0" ] && { set -- $rot0; sh_ settings put system user_rotation "$2"; sh_ settings put system accelerometer_rotation "$1"; } >/dev/null 2>&1
      [ -n "$asleep0" ] && sh_ input keyevent KEYCODE_SLEEP >/dev/null 2>&1
    fi
    sh_ pm uninstall $PKG >/dev/null 2>&1
    sh_ rm -f /sdcard/hp.xml /sdcard/hp.png >/dev/null 2>&1
  fi
  close_terminal
  real_forget
  emu_stop
  [ -n "$guard" ] && kill "$guard" 2>/dev/null
  [ -n "$TOOL" ] && $TOOL release >/dev/null 2>&1
  [ -n "$act" ] && claude-station activity stop "$act" >/dev/null 2>&1
  [ -n "$host_pid" ] && kill -9 "$host_pid" 2>/dev/null
  [ -n "$listen_pid" ] && kill -9 "$listen_pid" 2>/dev/null
  [ -f "$T/host.log" ] && cp "$T/host.log" "$W/host.log"
  rm -f "$HOME"/.config/systemd/user/homeport-action-bt-*.service
  systemctl --user reset-failed 'homeport-action-bt-*' >/dev/null 2>&1; systemctl --user daemon-reload >/dev/null 2>&1
  rm -rf "$T" "$SRC"
}
trap cleanup EXIT
# HUP too: a run started in the background by Claude's own tools has TERM and INT blocked (found 2026-11-24).
trap 'finish "$(cat "$W/stop" 2>/dev/null || echo "stopped: interrupted")"' TERM INT HUP

# Starts the emulator (unless it already runs) and waits until Android is up.
emu_start() {
  local i d card="" gpu=auto gpu_env=() bin=$TC/android-sdk/emulator/emulator avd=$EMU_DIR/avd
  # The RX 9060 XT (1002:7590) draws the phone's screen; the other graphics card keeps its own work.
  for d in /sys/class/drm/card*/device; do [ "$(cat "$d/device" 2>/dev/null)" = 0x7590 ] && { card=$(basename "$(readlink -f "$d")"); break; }; done
  [ -n "$card" ] && { gpu=host; gpu_env=(VK_DRIVER_FILES=/usr/share/vulkan/icd.d/radeon_icd.json 'MESA_VK_DEVICE_SELECT=1002:7590!' "DRI_PRIME=pci-$(echo "$card" | tr ':.' '__')"); }
  if [ "$($A -s "$S" get-state 2>/dev/null)" = device ]; then
    $A -s "$S" emu avd name 2>/dev/null | tr -d '\r' | grep -qx "$EMU_AVD" || finish "stopped: $S is some other emulator"
  else
    ss -ltnH 2>/dev/null | grep -qE ':558[67]\b' && finish "stopped: port 5586 or 5587 is already taken"
    [ -x "$bin" ] || finish "FAIL: no emulator program at $bin"
    [ -f "$EMU_SDK/$EMU_IMG/system.img" ] || finish "FAIL: no Android 14 image at $EMU_SDK/$EMU_IMG"
    mkdir -p "$avd/$EMU_AVD.avd" "$EMU_DIR/tmp" "$EMU_DIR/home"
    # Written before every start, so an old or changed virtual device can't give another phone shape.
    [ -f "$avd/$EMU_AVD.avd/config.ini" ] || note "Creating the virtual device $EMU_AVD"
    printf '%s\n' "avd.ini.encoding=UTF-8" "path=$avd/$EMU_AVD.avd" "target=android-34" > "$avd/$EMU_AVD.ini"
    printf '%s\n' "AvdId=$EMU_AVD" avd.ini.encoding=UTF-8 "image.sysdir.1=$EMU_IMG/" target=android-34 \
      tag.id=google_apis abi.type=x86_64 hw.cpu.arch=x86_64 hw.cpu.ncore=4 hw.ramSize=4096M vm.heapSize=512M \
      hw.lcd.width=$EMU_W hw.lcd.height=$EMU_H hw.lcd.density=600 hw.keyboard=no hw.mainKeys=no hw.accelerometer=yes \
      hw.gpu.enabled=yes hw.gpu.mode=$gpu disk.dataPartition.size=6G PlayStore.enabled=false \
      > "$avd/$EMU_AVD.avd/config.ini"
    note "Starting the emulator"
    env ANDROID_SDK_ROOT=$EMU_SDK ANDROID_HOME=$EMU_SDK ANDROID_AVD_HOME=$avd ANDROID_EMULATOR_HOME=$EMU_DIR/home ANDROID_TMPDIR=$EMU_DIR/tmp TMPDIR=$EMU_DIR/tmp "${gpu_env[@]}" \
      setsid "$bin" -avd "$EMU_AVD" -port 5586 -cores 4 -memory 4096 -no-window -no-audio -no-boot-anim -no-snapshot -read-only -gpu $gpu \
      > "$EMU_DIR/emulator.log" 2>&1 < /dev/null 9>&- &
    emu_pid=$!
  fi
  for i in $(seq 1 120); do
    [ -n "$emu_pid" ] && ! kill -0 "$emu_pid" 2>/dev/null && finish "FAIL: the emulator ended while starting"
    [ "$(timeout 5 $A -s "$S" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break
    [ "$i" = 120 ] && finish "FAIL: the emulator didn't finish starting"
    sleep 2
  done
  # An emulator that was already running is used only if it has the S25's shape.
  local size dens
  if [ -z "$emu_pid" ]; then
    size=$(sh_ wm size 2>/dev/null | tr -d '\r' | awk 'END {print $NF}')
    dens=$(sh_ wm density 2>/dev/null | tr -d '\r' | awk 'END {print $NF}')
    [ "$size" = ${EMU_W}x$EMU_H ] && [ "$dens" = $EMU_DPI ] ||
      finish "stopped: the emulator already running has another screen (size ${size:-unknown}, density ${dens:-unknown}; needed ${EMU_W}x$EMU_H and $EMU_DPI)"
  else
    # Settings only stick once Android's package manager answers.
    for i in $(seq 1 30); do sh_ pm path android 2>/dev/null | grep -q package: && break; sleep 1; done
    sh_ wm density $EMU_DPI >/dev/null 2>&1; sh_ settings put system font_scale $EMU_FONT >/dev/null 2>&1; sleep 2
    dens=$(sh_ wm density 2>/dev/null | tr -d '\r' | awk 'END {print $NF}'); size=$(sh_ wm size 2>/dev/null | tr -d '\r' | awk 'END {print $NF}')
    [ "$size" = ${EMU_W}x$EMU_H ] && [ "$dens" = $EMU_DPI ]; check $? "Emulator: the S25's screen" "$size, density $dens" "$size, density $dens"
    [ -z "$card" ] || { grep -q "RX 9060 XT" "$EMU_DIR/emulator.log"; check $? "Emulator: draws on the RX 9060 XT" "" "not named in emulator.log"; }
  fi
  # A brand-new Android covers the first full-screen app with its own one-time notice; a used phone has seen it.
  sh_ settings put secure immersive_mode_confirmations confirmed >/dev/null 2>&1
  # Keep the screen on, and wait for the home screen before anything is opened.
  sh_ svc power stayon true >/dev/null 2>&1
  for i in $(seq 1 60); do sh_ wm dismiss-keyguard >/dev/null 2>&1; focus | grep -qi launcher && break; sleep 1; done
  sleep 5
}
# Stops the emulator, only if this run started it and it still runs (otherwise the port may be someone else's).
emu_stop() {
  [ -n "$emu_pid" ] || return 0
  local i
  if kill -0 "$emu_pid" 2>/dev/null; then
    timeout 10 $A -s "$S" emu kill >/dev/null 2>&1
    for i in $(seq 1 60); do kill -0 "$emu_pid" 2>/dev/null || break; sleep 0.5; done
    kill -9 -- "-$emu_pid" 2>/dev/null     # anything it left behind in its own process group
    for i in $(seq 1 20); do $A devices | grep -q "^$S[[:space:]]" || break; sleep 0.5; done
  else say "The emulator already ended; nothing to stop"; fi
  emu_pid=""
  cp "$EMU_DIR/emulator.log" "$W/emulator.log" 2>/dev/null
  rm -rf "$EMU_DIR/tmp" "$EMU_DIR/home"
}

# Closes the test terminal on this PC's desktop (ending what runs inside it first, or Konsole asks to confirm).
close_terminal() {
  [ -n "$kpid" ] || return 0
  pkill -f "$W/typed.txt" 2>/dev/null; sleep 0.5
  kill "$kpid" 2>/dev/null; sleep 0.5; kill -9 "$kpid" 2>/dev/null
  kpid=""
}
# Removes the test phone from this PC's real Homeport again (REAL_PC=1 pairs it for a minute).
real_forget() {
  [ -n "$real_before" ] || return 0
  local name; name=$(diff <(echo "$real_before") <($HP devices 2>&1) | sed -n 's/^> \(.*\)  (id .*/\1/p' | head -1)
  real_before=""
  [ -n "$name" ] && $HP forget "$name" >/dev/null 2>&1
  return 0
}
# Runs a few lines of KWin script and prints what they print (one line).
kwin_js() {
  # Each call marks its own line (two calls in the same second must not read each other's answer).
  local tag="hpcheck$RANDOM$RANDOM" js name id t0
  js=$W/kwin-$tag.js; name=$tag
  echo "${1//hpcheck:/$tag:}" > "$js"; t0=$(date '+%Y-%m-%d %H:%M:%S')
  id=$(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$js" "$name" 2>/dev/null)
  qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null 2>&1; sleep 0.7
  qdbus6 org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.stop >/dev/null 2>&1
  qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$name" >/dev/null 2>&1; rm -f "$js"
  journalctl --user --since "$t0" --no-pager -o cat 2>/dev/null | grep -m1 -oE "$tag:.*" | cut -d: -f2-
}
# What is in front instead, for the failure line.
front_now() { kwin_js 'var a = workspace.activeWindow; print("hpcheck:" + (a ? a.resourceClass + " (" + a.caption + ")" : "nothing"));'; }
front_is_terminal() { [ "$(kwin_js 'print("hpcheck:" + (workspace.activeWindow ? workspace.activeWindow.pid : 0));')" = "$kpid" ]; }
# This PC's own Homeport and desktop: the keyboard helper in KDE, a real click, real typing. Types only
# into a full-screen terminal it opens itself, and only while that terminal is the active window.
real_pc() {
  local st r code typed m0 i n c spot sx sy tx ty vw x1 y1 x2 y2 f px1 px2 py1 py2 base edge
  rsince() { tail -n +"$1" "$REAL_LOG"; }
  note "Real PC: the automatic keyboard, a click and typing on this PC's own desktop"
  st=$($HP textfocus status 2>&1 | tail -1)
  case "$st" in ok*) ok "Real PC: Homeport is KDE's keyboard helper" ;; *) bad "Real PC: Homeport is KDE's keyboard helper" "$st"; return ;; esac
  grep -E ' (connected|disconnected)\.$' "$REAL_LOG" | tail -1 | grep -q ' connected\.$' &&
    { bad "Real PC check" "a phone is connected to this PC right now"; return; }
  real_before=$($HP devices 2>&1); devices0=$real_before
  code=$(timeout 15 $HP pair 2>&1 | grep -oE 'homeport1:[^ ]+'); [ -n "$code" ] || { bad "Real PC: pairing code" "none"; return; }
  go "Add PC" "Type the code instead"; go "Type the code instead" "Pairing code"
  need android.widget.EditText -c; sleep 0.5; mine; sh_ input text "$code"; sleep 0.5; mine; sh_ input keyevent KEYCODE_ENTER
  waitfor "You can now connect to it from anywhere." 25; r=$?; check $r "Real PC: pairing"; [ "$r" = 0 ] || return
  typed=$W/typed.txt; rm -f "$typed"
  WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-0} XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)} \
    konsole --fullscreen -e sh -c "stty -icanon min 1; cat > '$typed'" >/dev/null 2>&1 9>&- &
  kpid=$!; sleep 3
  kwin_js "var f=null; workspace.windowList().forEach(function(w){ if (w.pid == $kpid) f = w; }); if (f) workspace.activeWindow = f; print('hpcheck:' + (f ? 1 : 0));" >/dev/null
  front_is_terminal || { bad "Real PC: the test terminal is the active window" "it isn't; nothing was typed or clicked"; return; }
  m0=$(wc -l < "$REAL_LOG"); scrolltap "Connect now"
  r=1; for i in $(seq 1 25); do rsince "$m0" | grep -q ' connected\.$' && { r=0; break; }; mine; sleep 1; done
  check $r "Real PC: the phone connects" "$i s"; [ "$r" = 0 ] || return
  sleep 3; seen "Hide"; r=$?; [ "$r" = 1 ]; check $? "Real PC: a text box that already had focus doesn't pop the keyboard up on connecting"
  # The terminal opened before the phone connected. With the monitor off, the stand-in screen grows after
  # that and the terminal keeps its old size: a tap beyond it lands on the desktop and takes the focus away.
  # So make it fill the screen as it is now, and say how big it is.
  c=$(kwin_js "var f=null; workspace.windowList().forEach(function(w){ if (w.pid == $kpid) f = w; }); if (f) { f.fullScreen = false; f.frameGeometry = workspace.clientArea(KWin.FullScreenArea, f); f.fullScreen = true; workspace.activeWindow = f; } print('hpcheck:' + (f ? 1 : 0));")
  c=$(kwin_js "var f=null; workspace.windowList().forEach(function(w){ if (w.pid == $kpid) f = w; }); var g = f ? f.frameGeometry : null; print('hpcheck:' + (g ? g.width + 'x' + g.height : 'none') + ' of ' + workspace.virtualScreenSize.width + 'x' + workspace.virtualScreenSize.height);")
  note "Real PC: the test terminal fills $c"
  # Touch mode for everything here: a tap goes to the spot under the finger (inside the full-screen terminal),
  # never to wherever the PC's pointer happened to be.
  panel_open; seen "Trackpad" && { tapon "Trackpad"; sleep 0.4; }
  tapon "Close"; sleep 0.6
  # The Touch-mode taps, the drag and the zoom checks look at the whole PC screen: upright that is the band
  # across the middle (pinched all the way out), starting bt pixels down.
  local bt=$(( (SH - SW*9/16) / 2 ))
  whole() { [ -n "$UP" ] && { sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 0.1 >/dev/null 2>&1; sleep 1; }; return 0; }
  whole
  if front_is_terminal; then
    mine; sh_ input tap $px $py; waitfor "Hide" 5; check $? "Real PC: tapping into the text box opens the phone's keyboard"
    seen "Hide" || { card "Keyboard"; sleep 1; }
    if front_is_terminal; then
      mine; sh_ input text "hpcheck"; sleep 2
      grep -q hpcheck "$typed" 2>/dev/null; check $? "Real PC: typing from the phone arrives while Homeport is KDE's keyboard helper" "" "the terminal got: '$(head -c 40 "$typed" 2>/dev/null)'"
    else bad "Real PC: typing" "the test terminal lost focus; nothing was typed"; fi
  else bad "Real PC: click and typing" "the test terminal lost focus; nothing was clicked or typed"; fi
  # Touch mode: a tap must put the PC's pointer exactly under the finger, also in the far corner of the
  # picture (with the monitor off, KDE refuses positions beyond its stand-in screen's first size).
  seen "Hide" && { tapon "Hide"; sleep 1; }
  whole
  # Spots as "x% y%": inside, far right, far down. Not the lower right corner: KDE shows its notices there,
  # and a tap on one takes the focus away from the test terminal.
  for spot in "40 40" "90 50" "50 90"; do
    sx=${spot% *}; sy=${spot#* }
    if [ -n "$UP" ]; then tx=$((SW*sx/100)); ty=$((bt + SW*9/16*sy/100)); else vw=$((SH*16/9)); tx=$(( (SW-vw)/2 + vw*sx/100 )); ty=$((SH*sy/100)); fi
    if front_is_terminal; then
      mine; sh_ input tap $tx $ty; sleep 1
      c=$(kwin_js 'print("hpcheck:" + workspace.cursorPos.x + " " + workspace.cursorPos.y + " " + workspace.virtualScreenSize.width + " " + workspace.virtualScreenSize.height);')
      echo "$c" | awk -v sx=$sx -v sy=$sy '{ ex=$3*sx/100; ey=$4*sy/100; dx=$1-ex; dy=$2-ey; if (dx<0) dx=-dx; if (dy<0) dy=-dy; exit !(NF==4 && dx <= $3*0.03 && dy <= $4*0.03) }'
      check $? "Real PC: a tap at ${sx}% across, ${sy}% down the picture puts the pointer there" "pointer x y, screen w h: $c" "pointer x y, screen w h: ${c:-unknown}"
      shot "tap-$sx-$sy"
      seen "Hide" && { tapon "Hide"; sleep 1; }
    else bad "Real PC: tap at ${sx}% ${sy}%" "the test terminal lost focus to: $(front_now); nothing was tapped"; fi
  done
  # A drag across the far corner: the pointer must follow the finger by small steps. (0.12 jumped to the
  # nearest position KDE accepts and back on every move; KDE's "shake to find the pointer" then blew it up.)
  if front_is_terminal; then
    n=$(wc -l < "$REAL_LOG")
    if [ -n "$UP" ]; then x1=$((SW*40/100)); y1=$((bt + SW*9/16*82/100)); x2=$((SW*55/100)); y2=$((bt + SW*9/16*95/100))
    else vw=$((SH*16/9)); x1=$(( (SW-vw)/2 + vw*40/100 )); y1=$((SH*82/100)); x2=$(( (SW-vw)/2 + vw*55/100 )); y2=$((SH*95/100)); fi
    mine; sh_ input swipe $x1 $y1 $x2 $y2 1200; sleep 1
    c=$(kwin_js 'print("hpcheck:" + workspace.cursorPos.x + " " + workspace.cursorPos.y + " " + workspace.virtualScreenSize.width + " " + workspace.virtualScreenSize.height);')
    echo "$c" | awk '{ dx=$1-$3*0.55; dy=$2-$4*0.95; if (dx<0) dx=-dx; if (dy<0) dy=-dy; exit !(NF==4 && dx <= $3*0.03 && dy <= $4*0.03) }'
    check $? "Real PC: dragging along the lower edge keeps the pointer under the finger" "pointer x y, screen w h: $c" "pointer x y, screen w h: ${c:-unknown}"
    f=$(rsince "$n" | grep -c "found its place again"); [ "$f" -le 1 ]
    check $? "Real PC: the pointer moved there in small steps, without jumping back and forth" "$f jump" "$f jumps during one drag"
    seen "Hide" && { tapon "Hide"; sleep 1; }
  else bad "Real PC: drag along the lower edge" "the test terminal lost focus to: $(front_now); nothing was dragged"; fi
  # As a person would: zoomed in, sliding the pointer to the edges with a finger on the screen, and looking at the
  # picture on the phone. The pointer must stay the size it has in the middle. (0.12 passed every position
  # check and still showed a huge pointer near the right and lower edges: nothing looked at the picture.)
  if [ -n "$UP" ] && front_is_terminal; then
    px1=$((SW*25/100)); px2=$((SW*75/100)); py1=$((SH*50/100)); py2=$((SH*75/100))
    whole; mine; sh_ input tap $((SW/2)) $((SH/2)); sleep 1; seen "Hide" && { tapon "Hide"; sleep 1; }
    panel_open; seen "Touch" && { tapon "Touch"; sleep 0.4; }
    closecard; gonein "End Session (hold)" 5 || bad "Real PC, zoomed in" "the controls stayed open over the picture"
    sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 3 >/dev/null 2>&1; sleep 1
    # Takes a picture of the phone during "$2..." (a slow slide, or any command) and prints how big the
    # pointer looks in it: "size dots". Only the spot where the PC's pointer is gets measured (desktop items
    # and KDE notices show through the test terminal). The view and the pointer are read right before and
    # right after the picture, because the slide goes on meanwhile. When the spot can't be worked out it
    # prints "0 0" and says why in look-why.txt, so the check fails.
    pc_pointer() { kwin_js 'print("hpcheck:" + workspace.cursorPos.x + " " + workspace.cursorPos.y + " " + workspace.virtualScreenSize.width + " " + workspace.virtualScreenSize.height);'; }
    look() {
      local name=$1 job v1 v2 c1 c2 j1 j2 known=${MIDDLE:-0}; shift
      rm -f "$W/look-why.txt" "$W/zoom-$name.png"; mine; "$@" & job=$!; sleep "${LOOK_AFTER:-1.2}"
      view > "$W/v1" & j1=$!; pc_pointer > "$W/c1" & j2=$!; sleep 0.3
      sh_ screencap -p /sdcard/hp.png >/dev/null 2>&1; wait $j1 $j2
      view > "$W/v2" & j1=$!; pc_pointer > "$W/c2" & j2=$!; wait $j1 $j2
      $A -s "$S" pull /sdcard/hp.png "$W/zoom-$name.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png; wait $job
      v1=$(cat "$W/v1"); v2=$(cat "$W/v2"); c1=$(cat "$W/c1"); c2=$(cat "$W/c2"); rm -f "$W"/v[12] "$W"/c[12]
      # The crop is the picture's part of the screen; the spots are given from its top left corner. Without a
      # middle size yet, the pointer is taken to be 8 px per step of zoom (25 px measured at 3x).
      local top bot x1 y1 x2 y2 mid why
      read -r top bot x1 y1 x2 y2 mid why <<<"$(awk -v v1="$v1" -v v2="$v2" -v c1="$c1" -v c2="$c2" -v sw="$SW" -v sh="$SH" -v bt="$bt" -v mid="$known" '
        function val(v, k,  n, i, p) { n = split(v, p, " "); for (i = 1; i <= n; i++) if (index(p[i], k "=") == 1) return substr(p[i], length(k) + 2); return "" }
        function spot(v, c,  p, z, tx, ty) { z = val(v, "zoom"); tx = val(v, "tx"); ty = val(v, "ty")
          if (split(c, p, " ") != 4 || z + 0 <= 0 || tx == "" || ty == "" || p[3] + 0 <= 0 || p[4] + 0 <= 0) return 0
          X = tx + z * sw * p[1] / p[3]; Y = bt + ty + z * (sw * 9 / 16) * p[2] / p[4]; return 1 }
        BEGIN {
          if (!spot(v1, c1)) { print "0 0 0 0 0 0 0 no view line or pointer position before the picture"; exit }
          ax = X; ay = Y
          if (!spot(v2, c2)) { print "0 0 0 0 0 0 0 no view line or pointer position after the picture"; exit }
          if (mid + 0 < 6) mid = int(8 * val(v1, "zoom") + 0.5)
          top = bt + val(v1, "ty"); if (top < 0) top = 0; bot = val(v1, "bottom") + 0; if (bot <= 0 || bot > sh) bot = sh
          dx = X - ax; if (dx < 0) dx = -dx; dy = Y - ay; if (dy < 0) dy = -dy
          if (dx > 8 * mid || dy > 8 * mid) { printf "0 0 0 0 0 0 0 the pointer moved too far while the picture was taken (%d,%d to %d,%d)\n", ax, ay, X, Y; exit }
          if (ax < 0 || ax >= sw || ay < top || ay >= bot) { printf "0 0 0 0 0 0 0 the pointer spot %d,%d is off the picture\n", ax, ay; exit }
          printf "%d %d %d %d %d %d %d\n", top, bot, ax, ay - top, X, Y - top, mid }')"
      if [ -n "$why" ] || [ -z "$mid" ]; then echo "${why:-the spot could not be worked out}" > "$W/look-why.txt"; echo "0 0"; return; fi
      say "look $name: pointer expected at $x1,$((y1+top)) then $x2,$((y2+top)), size box for $mid px" >&2
      ffmpeg -v error -i "$W/zoom-$name.png" -vf "crop=$SW:$((bot-top)):0:$top" -f rawvideo -pix_fmt gray - 2>/dev/null |
        python3 tools/pointer-look.py "$SW" 120 "$x1" "$y1" "$x2" "$y2" "$mid"
    }
    lookwhy() { [ -f "$W/look-why.txt" ] && echo " ($(cat "$W/look-why.txt"))"; }
    base=$(look middle sh_ input swipe $px1 $py1 $((px1+60)) $((py1+60)) 3000); base=${base%% *}
    [ "${base:-0}" -ge 6 ]; check $? "Real PC, zoomed in: the pointer shows in the picture" "$base px tall" "nothing pointer-like in the picture (${base:-0} px)$(lookwhy); see zoom-middle.png"
    # The check must be able to tell a bigger pointer from a normal one: zoomed in further (5x instead of
    # 3x) the phone draws it 5/3 as big, and the picture has to show that.
    sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 1.667 >/dev/null 2>&1; sleep 1
    n=$(MIDDLE=$base look bigger sh_ input swipe $px1 $py1 $((px1+60)) $((py1+60)) 3000); n=${n%% *}
    [ "${base:-0}" -ge 6 ] && [ "${n:-0}" -ge $((base*14/10)) ]
    check $? "Real PC, zoomed in: this check can tell a bigger pointer from a normal one" "$n px tall at 5x, $base at 3x" "at 5x the pointer measured ${n:-0} px, $base at 3x: the check cannot see size$(lookwhy); see zoom-bigger.png"
    sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 0.6 >/dev/null 2>&1; sleep 1
    #          name         slides to get there: how many, from, to      then slowly, while looking    where the PC's pointer must be (x from-to, y from-to, in %)
    # (Into the corner, a little way back out so the whole pointer is in the picture, then slowly along the edge.)
    for edge in "lower-left   7 $px2 $py1 $px1 $py2   $px1 $py2 $((px1+200)) $py2   0 30 80 100" \
                "lower-right  7 $px1 $py1 $px2 $py2   $px2 $py2 $((px2-200)) $py2   70 100 80 100" \
                "right        1 $px2 $py2 $px2 $((py2-320))   $px1 $py2 $px1 $((py2-100))   85 100 10 75"; do
      set -- $edge
      for i in $(seq 1 $2); do mine; sh_ input swipe $3 $4 $5 $6 250; done
      case $1 in lower-left) mine; sh_ input swipe $px1 $py2 $((px1+90)) $((py2-90)) 250 ;; lower-right) mine; sh_ input swipe $px2 $py2 $((px2-90)) $((py2-90)) 250 ;; right) mine; sh_ input swipe $px2 $py2 $((px2-45)) $((py2-45)) 250 ;; esac
      sleep 0.5
      n=$(MIDDLE=$base look "$1" sh_ input swipe $7 $8 $9 ${10} 3000); n=${n%% *}
      c=$(kwin_js 'print("hpcheck:" + workspace.cursorPos.x + " " + workspace.cursorPos.y + " " + workspace.virtualScreenSize.width + " " + workspace.virtualScreenSize.height);')
      echo "$c" | awk -v a=${11} -v b=${12} -v e=${13} -v f=${14} '{ x=$1*100/$3; y=$2*100/$4; exit !(NF==4 && x>=a && x<=b && y>=e && y<=f) }'
      check $? "Real PC, zoomed in: the touchpad takes the pointer to the $1 edge" "pointer x y, screen w h: $c" "pointer x y, screen w h: ${c:-unknown}"
      [ -n "$n" ] && [ "$n" -ge $((base/2)) ] && [ "$n" -lt $((base*2)) ]
      check $? "Real PC, zoomed in: the pointer shows at its usual size at the $1 edge" "$n px tall, $base in the middle" "${n:-?} px tall there, $base in the middle$(lookwhy); see zoom-$1.png"
    done
    sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 0.1 >/dev/null 2>&1; sleep 2
  elif [ -n "$UP" ]; then bad "Real PC, zoomed in" "the test terminal lost focus to: $(front_now); nothing was looked at"
  else res "Real PC, zoomed in: only checked upright"; fi
  # Touchpad taps and the automatic keyboard, as a thumb does them (0.14): Trackpad mode, the filled
  # view, the test terminal in front, the phone keyboard closed. One-finger monkey scripts give the exact timing.
  if [ -n "$UP" ] && front_is_terminal; then
    local gx=$((SW/2)) gy=$((SH*76/100)) pc0 pc1 nl0 nl1 lg0 g
    mine; panel_open; seen "Touch" && { tapon "Touch"; sleep 0.4; }
    closecard; gonein "End Session (hold)" 5 || bad "Real PC, touchpad" "the controls stayed open over the picture"
    seen "Hide" && { tapon "Hide"; sleep 1; }
    # The filled view: from the whole picture (the zoom checks above end there), "Fit" fills it.
    whole; panel_open; tapon "Fit"; sleep 0.8; tapon "Close"; sleep 0.8
    # In the filled view the same finger travel covers fill times fewer PC pixels, so the travel limits
    # are divided by fill, rounded up. Nothing else about N1 to N6 changes.
    local fill l1 l2 l4; fill=$(vf "$(view)" fill)
    read -r l1 l2 l4 <<<"$(awk -v f="${fill:-1}" 'BEGIN { split("15 5 150", a); for (i = 1; i <= 3; i++) { v = a[i] / f; printf "%d ", (v == int(v)) ? v : int(v) + 1 } }')"
    note "Real PC: filled zoom $fill, pointer travel limits $l1, $l2 and $l4 PC pixels"
    pcx() { kwin_js 'print("hpcheck:" + workspace.cursorPos.x);'; }
    nclicks() { applog | grep -c 'click button=272'; }
    # one finger with exact timing: words like "D x y", "M x y", "U x y", "W ms"
    gest() {
      { printf 'type= raw events\ncount= 10\nspeed= 1.0\nstart data >>\n'; local a
        for a in "$@"; do set -- $a; case $1 in
          D) echo "DispatchPointer(0,0,0,$2,$3,1,1,0,1,1,0,0)" ;; M) echo "DispatchPointer(0,0,2,$2,$3,1,1,0,1,1,0,0)" ;;
          U) echo "DispatchPointer(0,0,1,$2,$3,1,1,0,1,1,0,0)" ;; W) echo "UserWait($2)" ;; esac; done; } > "$W/g.txt"
      $A -s "$S" push "$W/g.txt" /sdcard/hp-g.txt >/dev/null 2>&1; sh_ monkey -f /sdcard/hp-g.txt 1 >/dev/null 2>&1; sh_ rm -f /sdcard/hp-g.txt; }
    room() { mine; sh_ input swipe $((SW*8/10)) $gy $((SW*2/10)) $gy 200; sh_ input swipe $((SW*8/10)) $gy $((SW*2/10)) $gy 200; sleep 0.5; }
    words() { local i a=(); for i in $(seq 1 $(( $1 / $2 ))); do a+=("W|$3" "M|$((gx + $2*i))|$gy"); done; echo "${a[@]}"; }
    run() { local w=() t; for t in "$@"; do w+=("${t//|/ }"); done; mine; gest "${w[@]}"; }
    # N1
    room; pc0=$(pcx); nl0=$(nclicks); lg0=$(logn)
    run "D|$gx|$gy" "W|300" $(words 20 2 12) "W|30" "U|$((gx+20))|$gy"; sleep 1.5; pc1=$(pcx)
    [ "$(( ${pc1:-0} - ${pc0:-0} ))" -ge $l1 ] && [ "$(nclicks)" = "$nl0" ] && ! seen "Hide"
    check $? "Real PC, touchpad N1: a small slow slide moves the pointer and does not click" "pointer $pc0 to $pc1, clicks $(( $(nclicks) - nl0 ))" "pointer x $pc0 to $pc1 (needs $l1 or more), new clicks $(( $(nclicks) - nl0 )) (needs 0)"
    # N2
    room; pc0=$(pcx); nl0=$(nclicks)
    run "D|$gx|$gy" $(words 24 8 15) "W|15" "U|$((gx+24))|$gy"; sleep 1.5; pc1=$(pcx)
    [ "$(( ${pc1:-0} - ${pc0:-0} ))" -ge $l2 ] && [ "$(nclicks)" = "$nl0" ]
    check $? "Real PC, touchpad N2: a short quick slide does not click" "pointer $pc0 to $pc1, clicks $(( $(nclicks) - nl0 ))" "pointer x $pc0 to $pc1 (needs $l2 or more), new clicks $(( $(nclicks) - nl0 )) (needs 0)"
    seen "Hide" && { tapon "Hide"; sleep 1; }
    # N3
    nl0=$(nclicks)
    run "D|$gx|$gy" "W|30" "M|$((gx+4))|$gy" "W|30" "U|$((gx+4))|$gy"; sleep 1.5
    [ "$(( $(nclicks) - nl0 ))" = 1 ]
    check $? "Real PC, touchpad N3: a tap with a wobble still clicks" "" "new clicks $(( $(nclicks) - nl0 )) (needs exactly 1)"
    sleep 1; seen "Hide" && { tapon "Hide"; sleep 1; }
    # N4
    room; pc0=$(pcx); lg0=$(logn)
    run "D|$gx|$gy" "W|40" "U|$gx|$gy" "W|90" "D|$gx|$gy" "W|120" $(words 120 3 25) "W|300" "U|$((gx+120))|$gy"; sleep 2; pc1=$(pcx)
    g=$(applog | tail -n +$((lg0+1)))
    [ "$(( ${pc1:-0} - ${pc0:-0} ))" -ge $l4 ] && ! echo "$g" | grep -q 'Keyboard visible=true' && echo "$g" | grep -q 'keyboard not opened: that was a drag'
    check $? "Real PC, touchpad N4: double tap, hold and drag is not cut short by the keyboard" "pointer $pc0 to $pc1" "pointer x $pc0 to $pc1 (needs $l4 or more); keyboard opened: $(echo "$g" | grep -c 'Keyboard visible=true'); drag line: $(echo "$g" | grep -c 'that was a drag')"
    seen "Hide" && { tapon "Hide"; sleep 1; }
    # N5
    n=$(wc -c < "$typed" 2>/dev/null || echo 0); lg0=$(logn)
    run "D|$gx|$gy" "W|40" "U|$gx|$gy" "W|250" "D|$gx|$gy" $(words 80 5 25) "U|$((gx+80))|$gy"; sleep 2
    g=$(applog | tail -n +$((lg0+1)))
    ! seen "Hide" && [ "$(wc -c < "$typed" 2>/dev/null || echo 0)" = "$n" ] && echo "$g" | grep -q 'keyboard not opened: finger back on the screen'
    check $? "Real PC, touchpad N5: a tap, then straight back to the touchpad: no keyboard" "" "keyboard on screen: $(seen Hide && echo yes || echo no); log line: $(echo "$g" | grep -c 'finger back on the screen')"
    seen "Hide" && { tapon "Hide"; sleep 1; }
    # N6
    run "D|$gx|$gy" "W|40" "U|$gx|$gy"; waitfor "Hide" 4; check $? "Real PC, touchpad N6: a tap and then rest: the keyboard opens"
    seen "Hide" && { tapon "Hide"; sleep 1; }
  elif [ -n "$UP" ]; then bad "Real PC, touchpad" "the test terminal lost focus to: $(front_now); nothing was tried"
  else res "Real PC, touchpad: only checked upright"; fi
  close_terminal; sleep 1
  seen "Hide" && { tapon "Hide"; sleep 0.8; }
  card "End Session (hold)" -h; sleep 1.5
  n=$(rsince "$m0" | grep -c 'KDE refused a click')
  pgrep -f "$W/typed.txt" >/dev/null; r=$?; [ "$r" = 1 ]; check $? "Real PC: the test terminal is closed again"
  res "Real PC: clicks KDE refused at first and Homeport retried: $n"
  rsince "$m0" | grep -q 'text focus: sent to'; check $? "Real PC: the PC told the phone about text focus"
  rsince "$m0" | grep -q 'input not delivered\|refused a click twice'; r=$?; [ "$r" = 1 ]; check $? "Real PC: every click and key was delivered"
  real_forget
  [ "$($HP devices 2>&1 | wc -l)" = "$(echo "${devices0:-}" | wc -l)" ]; check $? "Real PC: the test phone was removed from this PC again"
}

# Ends the run. "FAIL..." and "stopped..." reasons end it early; anything else is the normal end.
finish() {
  # Never from inside $(...) or a pipe: hand over to the main shell.
  if [ "$BASHPID" != "$MAIN" ]; then echo "$1" > "$W/stop"; kill -TERM "$MAIN"; exit 0; fi
  trap - TERM INT HUP
  local c code=0
  case "$1" in FAIL*) bad "Run" "${1#FAIL: }" ;; esac
  # Whatever the run was doing, losing the emulator it started is a failure, not just a stop.
  [ -n "$emu_pid" ] && ! kill -0 "$emu_pid" 2>/dev/null && bad "Run" "the emulator this run started ended during it"
  if [ -n "$on_device" ]; then
    c=$(crash) && bad "The app crashed during the run" "$(echo "$c" | cut -c1-200)"
    grep -q FAIL "$OUT" && focus | grep -q "$PKG" && { shot failure; $A -s "$S" pull /sdcard/hp.xml "$W/failure-screen.xml" >/dev/null 2>&1; sh_ cat /sdcard/Android/data/$PKG/files/devlog/app.log > "$W/app-devlog.txt" 2>/dev/null; }
  fi
  cleanup
  say "END: $1"; echo "== Results ($DEVNAME, $(git rev-parse --short HEAD))"; cat "$OUT"
  case "$1" in stopped*) code=3 ;; esac
  if grep -q FAIL "$OUT"; then code=1; echo "Evidence: $W/ (failure.png, crash.txt, app-devlog.txt, host.log)"
  elif [ "$code" = 0 ] && [ "$1" = "break test done" ]; then
    if [ -z "$(git status --porcelain --untracked-files=no)" ]; then
      mkdir -p "$HOME/.cache/homeport/checked"
      echo "$(date -Is) break test passed on $TARGET" >> "$HOME/.cache/homeport/checked/$(git rev-parse HEAD)"
      echo "PASSED on the $DEVNAME; recorded for $(git rev-parse --short HEAD)"
    else echo "PASSED on the $DEVNAME (not recorded: there are uncommitted changes)"; fi
  fi
  exit $code
}

# Turns the device sideways (cleanup puts it back).
turn()    { sh_ settings put system accelerometer_rotation 0; sh_ settings put system user_rotation 1; sleep 1; }
# Stops when the person takes the device: the home screen or another app in front, seen twice in a row.
# Notifications, the shade, the keyboard and turning the device only make it wait (never tap through them).
mine() {
  [ "$TARGET" = s25 ] && $H released 2>/dev/null | grep -qi yes && finish "stopped: you took the phone back"
  local f away=0 c
  for _ in $(seq 1 60); do
    f=$(focus)
    case "$f" in
      *"$PKG"*) return 0 ;;
      # A drop-down menu or dialog of the app's own: its window has no package in the name.
      *"Pop-Up Window"*|*PopupWindow*)
         sh_ dumpsys activity activities 2>/dev/null | grep -m1 -E 'topResumedActivity|mResumedActivity' | grep -q "$PKG" && return 0
         away=$((away + 1)); [ "$away" -ge 2 ] && finish "stopped: something else came to the front (a pop-up)" ;;
      *NotificationShade*|*StatusBar*|*HeadsUp*|*systemui*|*InputMethod*|*inputmethod*|*honeyboard*|*"=null"*|"") away=0 ;;
      *) away=$((away + 1))
         if [ "$away" -ge 2 ]; then
           c=$(crash) && finish "FAIL: the test copy crashed: $(echo "$c" | cut -c1-200)"
           finish "stopped: something else came to the front ($(echo "$f" | sed -E 's/.* u0 //; s/[}/].*//'))"
         fi ;;
    esac
    sleep 1
  done
  finish "stopped: the test copy wasn't in front for a minute"
}
# The screen's layout as XML. It is searched on this PC: the grep on older phones (Android 9) silently
# drops the last elements of the one long line, which made buttons "disappear" at random.
screen_xml() { $A -s "$S" exec-out "rm -f /sdcard/hp.xml; uiautomator dump /sdcard/hp.xml >/dev/null 2>&1; cat /sdcard/hp.xml 2>/dev/null"; }
# Corners "left top right bottom" of the first element whose text or description is exactly $1 (or whose class is $1 with -c).
bounds() {
  local t attr; t=$(printf '%s' "$1" | sed 's/[][\\.*^$()+?{}|]/\\&/g')
  attr='(text|content-desc)="'"$t"'"'; [ "${2:-}" = -c ] && attr='class="'"$t"'"'
  screen_xml | grep -oE '<node [^>]*>' | grep -E "$attr" | head -1 |
    grep -oE 'bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | grep -oE '[0-9]+' | tr '\n' ' '
}
# Centre "x y" of the same element.
pos()     { bounds "$@" | awk '{if (NF==4) print int(($1+$3)/2), int(($2+$4)/2)}'; }
seen()    { [ -n "$(pos "$@")" ]; }
tapon()   { local p; mine; p=$(pos "$@"); [ -n "$p" ] || return 1; sh_ input tap $p; }
# Taps $1, scrolling down once if it isn't on the screen (short sideways screens).
scrolltap() { local wh; tapon "$1" && return 0
              wh=$(sh_ dumpsys window displays | grep -m1 -oE 'cur=[0-9]+x[0-9]+' | cut -d= -f2); mine
              sh_ input swipe $(( ${wh%x*} / 2 )) $(( ${wh#*x} * 4 / 5 )) $(( ${wh%x*} / 2 )) $(( ${wh#*x} / 3 )) 250; sleep 0.6
              need "$1"; }
need()    { local i; for i in 1 2 3 4 5 6 7 8; do tapon "$@" && return 0; sleep 0.5; done; finish "FAIL: couldn't find '$1' on the screen"; }
# Taps $1 until $2 shows. If $1 isn't on the screen (a short sideways screen), scrolls down and looks again.
go()      { local i wh; for i in 1 2 3 4 5; do
              tapon "$1" || { wh=$(sh_ dumpsys window displays | grep -m1 -oE 'cur=[0-9]+x[0-9]+' | cut -d= -f2); mine
                              sh_ input swipe $(( ${wh%x*} / 2 )) $(( ${wh#*x} * 4 / 5 )) $(( ${wh%x*} / 2 )) $(( ${wh#*x} / 3 )) 250; sleep 0.6; tapon "$1"; }
              for _ in 1 2 3; do seen "$2" && return 0; sleep 0.5; done; done; finish "FAIL: '$1' didn't lead to '$2'"; }
hold()    { local p; mine; p=$(pos "$1"); [ -n "$p" ] || finish "FAIL: couldn't find '$1' on the screen"; sh_ input swipe $p $p "${2:-3300}"; }
waitfor() { local i; for i in $(seq 1 "$2"); do seen "$1" && return 0; mine; sleep 1; done; return 1; }
gonein()  { local i; for i in $(seq 1 "$2"); do seen "$1" || return 0; sleep 0.5; done; return 1; }
mark()    { wc -l < "$T/host.log"; }
since()   { tail -n +"$1" "$T/host.log"; }
connected_since() { local i; for i in $(seq 1 "$2"); do since "$1" | grep -q ' connected\.' && { SECS=$i; return 0; }; mine; sleep 1; done; return 1; }
# Taps a spot $3 times and sets N to the left clicks the test PC got.
clicks()  { local n i; seen "End Session (hold)" && { tapon "Close"; sleep 0.6; }   # the panel stays open until closed
            n=$(mark); N=0; for i in $(seq 1 "$3"); do [ $((i % 5)) = 1 ] && mine; sh_ input tap "$1" "$2"; done; sleep 1.5
            N=$(since "$n" | grep -c 'Button { code: 272, pressed: true }'); }
# The test copy's own log (its times are the device's clock), for checks that need exact timing.
applog()  { sh_ "cat /sdcard/Android/data/$PKG/files/devlog/app.log 2>/dev/null || run-as $PKG cat /sdcard/Android/data/$PKG/files/devlog/app.log" 2>/dev/null | tr -d '\r'; }
logn()    { applog | wc -l; }
logwait() { local i; for i in $(seq 1 "$3"); do applog | tail -n +$(($2+1)) | grep -q "$1" && return 0; sleep 1; done; return 1; }
# Seconds from the last line matching $1 to the last line matching $2, looking only after line $3 of the log.
between() { applog | tail -n +$(($3+1)) | awk -v a="$1" -v b="$2" '
  function secs(l,  t) { split(substr(l, index(l, "T") + 1, 12), t, ":"); return t[1]*3600 + t[2]*60 + t[3] }
  $0 ~ a { ta = secs($0) } $0 ~ b { tb = secs($0) } END { if (ta != "" && tb != "" && tb >= ta) printf "%.1f", tb - ta }'; }
inrange() { [ -n "$1" ] && awk -v v="$1" -v lo="$2" -v hi="$3" 'BEGIN { exit !(v >= lo && v <= hi) }'; }
upright() { sh_ dumpsys window displays | grep -m1 -oE 'cur=[0-9]+x[0-9]+' | awk -F'[=x]' '{exit !($2<$3)}'; }
panel_open() { seen "End Session (hold)" && return 0; need "Controls"; sleep 0.8; }
# Taps (or with -h holds) a button in the controls, opening them first.
card() { local i p; for i in 1 2 3 4; do
           if [ "${2:-}" = -h ]; then
             panel_open; p=$(pos "$1"); [ -n "$p" ] && { mine; sh_ input swipe $p $p 3300; return 0; }
           else panel_open; tapon "$1" && return 0; fi; done
         finish "FAIL: couldn't find '$1' in the controls"; }
# The start screen (no PC yet) as it stands now: every text can be read and the whole "Add your PC" button is in
# view without scrolling. $1 = upright or sideways.
start_screen() {
  local r; shot "start-$1"; screen_xml > "$W/start-$1.xml"
  r=$(python3 - "$W/start-$1.xml" "$W/start-$1.png" $EMU_DPI <<'PY'
import difflib,re,subprocess,sys,xml.etree.ElementTree as E
from PIL import Image,ImageOps
xml,png,dp=sys.argv[1],sys.argv[2],int(sys.argv[3])/160
box=lambda n:[int(v) for v in re.findall(r"\d+",n.get("bounds"))]
try: root=E.parse(xml).getroot()
except Exception as e: sys.exit(print("the screen's layout couldn't be read") or 1)
up={c:p for p in root.iter() for c in p}
t=next((n for n in root.iter("node") if n.get("text")=="Add your PC"),None)
if t is None: sys.exit(print("the button is below the edge") or 1)
b=t
while b in up and b.get("clickable")!="true": b=up[b]
view=b
while view in up and view.get("scrollable")!="true": view=up[view]
x1,y1,x2,y2=box(b) if b.get("bounds") else box(t)
top,bottom=(box(view)[1],box(view)[3]) if view.get("bounds") else (0,10**6)
if (y2-y1)<40*dp or y2>bottom-4*dp or y1<top: sys.exit(print(f"only part of the button is in view (rows {y1} to {y2}, the view ends at {bottom})") or 1)
img=Image.open(png).convert("L"); clean=lambda v:re.sub(r"\W","",v).lower()
for w in ("Control your PC from here","Pair this phone with your SteamOS PC once. After that, tap the PC to see and use its screen from anywhere.","Add your PC"):
    n=next((n for n in root.iter("node") if n.get("text")==w),None)
    if n is None: sys.exit(print(f"'{w[:26]}' isn't in view") or 1)
    a=box(n); c=img.crop((a[0]-6,a[1]-6,a[2]+6,a[3]+6)); o=Image.new("L",(c.width+80,c.height+80),c.getpixel((0,0))); o.paste(c,(40,40))
    if o.getpixel((0,0))<128: o=ImageOps.invert(o)
    o.save(png[:-4]+"-text.png"); read=subprocess.run(["tesseract",png[:-4]+"-text.png","-","--psm","6"],capture_output=True,text=True).stdout
    if difflib.SequenceMatcher(None,clean(read),clean(w)).ratio()<0.95: sys.exit(print(f"'{w[:26]}' can't be read in full, it reads: "+" / ".join(read.split("\n"))[:80]) or 1)
print(f"button at rows {y1} to {y2}, the view ends at {bottom}")
PY
  ); check $? "Start screen $1: all of it is readable and Add your PC is in view" "$r" "$r"
}
# The PC's name on its card can be read in full: cuts it out of a screenshot and reads it back. $1 = name, $2 = picture.
name_readable() {
  local b r; b=$(bounds "$1"); shot "$2"
  r=$(python3 - "$W/$2.png" "$1" $b <<'PY'
import re,subprocess,sys
from PIL import Image
if len(sys.argv)<7: sys.exit(print("the name isn't on the screen") or 1)
x1,y1,x2,y2=map(int,sys.argv[3:7]); i=Image.open(sys.argv[1]).convert("L").crop((x1-6,y1-6,x2+6,y2+6))
o=Image.new("L",(i.width+80,i.height+80),i.getpixel((0,0))); o.paste(i,(40,40)); f=sys.argv[1][:-4]+"-name.png"; o.save(f)
t=subprocess.run(["tesseract",f,"-","--psm","6"],capture_output=True,text=True).stdout.strip()
print("it reads: "+" / ".join(l for l in t.splitlines() if l.strip()))
sys.exit(re.sub(r"\s","",t).lower()!=re.sub(r"\s","",sys.argv[2]).lower())
PY
  ); check $? "PC card: the name \"$1\" can be read in full next to PC actions" "$r" "$r"
}
# Renames the PC on the home screen from $1 to $2.
rename_pc() {
  local i; need "More"; need "Rename"; sleep 0.6; need android.widget.EditText -c; sleep 0.4
  mine; sh_ input keyevent KEYCODE_MOVE_END; sh_ input keyevent $(for i in $(seq 1 $((${#1} + 2))); do printf 'KEYCODE_DEL '; done)
  sh_ input text "$(printf '%s' "$2" | sed 's/ /%s/g')"; sleep 0.4; need "Save"; sleep 0.8
}
home_card() {
  name_readable "Break Test PC" card-name
  rename_pc "Break Test PC" "Living Room Gaming PC"; name_readable "Living Room Gaming PC" card-name-long
  rename_pc "Living Room Gaming PC" "Break Test PC"
}
start_host() {
  HOME="$T/home" PATH="$T/bin:$PATH" HOMEPORT_CONTROL_SOCKET="$T/ctl.sock" HOMEPORT_TEST_PATTERN=1 HOMEPORT_NO_TRAY=1 RUST_LOG=info \
    setsid "$HOST_BIN" run >> "$T/host.log" 2>&1 < /dev/null 9>&- &
  host_pid=$!
  local n; n=$(grep -c 'waiting for phones' "$T/host.log")
  for _ in $(seq 1 40); do [ "$(grep -c 'waiting for phones' "$T/host.log")" -gt "$n" ] && return 0; sleep 0.5; done; return 1
}
stop_host() { [ -n "$host_pid" ] && kill -9 "$host_pid" 2>/dev/null; host_pid=""; sleep 0.5; }
# Tells the test PC a text box got ($1 = true) or lost (false) keyboard focus, as KDE's helper would.
tf() { python3 -c "import socket,sys; s=socket.socket(socket.AF_UNIX); s.settimeout(3); s.connect(sys.argv[1]); s.sendall(('{\"op\":\"text_focus\",\"active\":%s}\n'%sys.argv[2]).encode()); s.recv(200)" "$T/ctl.sock" "$1" 2>/dev/null; }

# The upright checks (U1 to U8, 0.15). The app's debug build answers app.homeport.DEBUG_VIEW with one log line
# saying where the view is; the pictures are looked at on this PC (ffmpeg gives the pixels, python counts them).
view()    { local l; l=$(logn); sh_ am broadcast -a app.homeport.DEBUG_VIEW -p $PKG >/dev/null 2>&1; sleep 0.5; applog | tail -n +$((l+1)) | grep -m1 -o 'view zoom=.*'; }
vf()      { echo "$1" | grep -oE " $2=[^ ]+" | head -1 | cut -d= -f2; }       # one value of a view line
near()    { awk -v a="$1" -v b="$2" -v t="$3" 'BEGIN { exit !(a != "" && b != "" && a-b <= t && b-a <= t) }'; }
pixels()  { ffmpeg -v error -i "$W/$1.png" -vf "format=rgb24,crop=$2" -f rawvideo - 2>/dev/null; }   # pixels <shot> w:h:x:y
# "brightness R G B" (means) of a 40 x 40 patch around x y: the empty background is black (0), the test picture is not.
patch()   { pixels "$1" "40:40:$(($2-20)):$(($3-20))" | python3 -c 'import sys; d=sys.stdin.buffer.read(); n=len(d)//3 or 1; print(sum(max(d[i:i+3]) for i in range(0,len(d),3))//n, *(sum(d[c::3])//n for c in range(3)))'; }
inpicture() { local b; read -r b _ <<<"$(patch "$@")"; [ "${b:-0}" -gt 60 ]; }
spots9()  { local x y n=0; for x in 15 50 85; do for y in 15 50 85; do inpicture "$1" $((SW*x/100)) $((SH*y/100)) && n=$((n+1)); done; done; echo $n; }
# First and last pixel of a one-pixel line that is not the empty background.
span()    { pixels "$1" "$2" | python3 -c 'import sys; d=sys.stdin.buffer.read(); on=[i//3 for i in range(0,len(d),3) if max(d[i:i+3])>40]; print(on[0] if on else -1, on[-1] if on else -1)'; }
# Where the keys bar starts: the first of 30 rows that are the "Typed" strip's blue at both screen edges
# (the test picture has thin lines of similar blue).
keystop() { { pixels "$1" "1:$SH:4:0"; pixels "$1" "1:$SH:$((SW-8)):0"; } | python3 -c '
import sys; d=sys.stdin.buffer.read(); h=len(d)//6; run=0
blue=lambda i: abs(d[i]-13)<14 and abs(d[i+1]-71)<14 and abs(d[i+2]-161)<14
for y in range(h):
    run = run+1 if blue(y*3) and blue((h+y)*3) else 0
    if run == 30: print(y-29); break'; }
imetop()  { sh_ dumpsys window 2>/dev/null | grep -E 'type=ime' | grep 'visible=true' | grep -oE 'frame=\[[0-9]+,[0-9]+\]' | head -1 | grep -oE '[0-9]+\]$' | tr -d ']'; }
closecard() { seen "End Session (hold)" && { tapon "Close"; sleep 0.8; }; return 0; }
slide()   { mine; sh_ input swipe "$1" "$2" "$3" "$4" "${5:-300}"; }
pinput()  { since $(($1+1)) | grep -cE "test input: $2"; }                    # pinput <mark> <regex>
isfilled() { [ "$(vf "$1" following)" = true ] && near "$(vf "$1" zoom)" "$(vf "$1" fill)" 0.02; }
frames()  { sh_ dumpsys gfxinfo $PKG framestats 2>/dev/null | tr -d '\r' | grep -E '^(Total frames rendered|Janky frames:)' | head -2 | tr '\n' ' '; }

upright_checks() {
  local v w n z f m b i t prev lim rt top bot x0 x1 y esc it kt lc t0 t1 l
  # These checks are for Trackpad mode, whatever the mode switches before them left behind.
  panel_open; seen "Touch" && { tapon "Touch"; sleep 0.4; }
  closecard; sleep 1
  # U1: right after connecting upright the picture is everywhere.
  shot upright-filled; n=$(spots9 upright-filled); v=$(view)
  [ "$n" = 9 ]; check $? "U1 upright: the picture fills the screen" "$n of 9 spots" "$n of 9 spots show the picture"
  isfilled "$v"; check $? "U1 upright: the view is filled and follows the pointer" "$v" "${v:-no view line}"
  # U2: a finger anywhere moves the pointer and clicks.
  for y in 20 85; do
    m=$(mark); slide $((SW/2-100)) $((SH*y/100)) $((SW/2+100)) $((SH*y/100)); sleep 1
    n=$(pinput "$m" 'Pointer(Move|To)'); [ "$n" -gt 0 ] && [ "$(pinput "$m" '(Text|Key|Button)')" = 0 ]
    check $? "U2 upright: a slide at $y% height moves the pointer" "$n moves" "$n moves, $(pinput "$m" '(Text|Key|Button)') keys or clicks"
  done
  sleep 0.5; m=$(mark); mine; sh_ input tap $((SW*80/100)) $((SH*85/100)); sleep 1.2
  t0=$(pinput "$m" 'Button \{ code: 272, pressed: true'); t1=$(pinput "$m" 'Button \{ code: 272, pressed: false')
  [ "$t0" = 1 ] && [ "$t1" = 1 ] && [ "$(pinput "$m" '(Text|Key)')" = 0 ]
  check $? "U2 upright: a tap low on the screen is one click" "" "$t0 presses, $t1 releases"
  # U3: the view goes with the pointer, to both ends of the PC screen.
  # Dynamic cursor keeps a 32 dp edge margin, so the picture stops that far past each end.
  dens=$(sh_ wm density | tr -d '\r' | awk '/Override/ {o=$3} /Physical/ {p=$3} END {print (o ? o : p)}')
  em=$(awk "BEGIN { printf \"%.1f\", 32*${dens:-160}/160 }")
  rt=$(awk "BEGIN { printf \"%.1f\", $SW - $SW*$SH/int($SW*9/16) - $em }")
  for lim in left right; do
    prev=none
    for i in $(seq 1 14); do
      if [ $lim = left ]; then slide $((SW*80/100)) $((SH*30/100)) $((SW*15/100)) $((SH*30/100)); else slide $((SW*15/100)) $((SH*30/100)) $((SW*80/100)) $((SH*30/100)); fi
      sleep 0.7; v=$(view); t=$(vf "$v" tx); [ "$t" = "$prev" ] && break; prev=$t
    done
    shot u3-$lim
    if [ $lim = left ]; then near "$t" "$em" 2; check $? "U3 upright: the view follows to the left end" "tx $t" "tx ${t:-unknown}, expected $em"
    else near "$t" "$rt" 2; check $? "U3 upright: the view follows to the right end" "tx $t, expected $rt" "tx ${t:-unknown}, expected $rt"; fi
  done
  # The middle of the screen shows the red bar at the left end of the test picture, the cyan one at the right end.
  # Seven heights are looked at, because the test picture's moving rainbow line can cross one or two of them.
  reds=0; cyans=0
  for y in 20 25 30 35 40 45 50; do
    read -r _ x0 _ b <<<"$(patch u3-left $((SW/2)) $((SH*y/100)))"; read -r _ x1 _ n <<<"$(patch u3-right $((SW/2)) $((SH*y/100)))"
    [ "${x0:-0}" -gt 180 ] && [ "${b:-255}" -lt 90 ] && reds=$((reds+1))
    [ "${x1:-255}" -lt 90 ] && [ "${n:-0}" -gt 180 ] && cyans=$((cyans+1))
  done
  [ $reds -ge 5 ] && [ $cyans -ge 5 ]
  check $? "U3 upright: the two ends show different parts of the picture" "red at $reds of 7 heights at the left, cyan at $cyans of 7 at the right" "red at $reds of 7 heights at the left (needs 5), cyan at $cyans of 7 at the right (needs 5)"
  # U4: pinched out, the whole PC screen is a band across the middle; Fit goes back.
  closecard; l=$(logn)
  sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 0.1 >/dev/null 2>&1; sleep 1
  shot upright-whole
  read -r top bot <<<"$(span upright-whole "1:$SH:300:0")"; read -r x0 x1 <<<"$(span upright-whole "$SW:1:0:$((SH/2-150))")"
  near "$top" $(( (SH - SW*9/16) / 2 )) 3 && near $((bot - top + 1)) $((SW*9/16)) 3 && [ "$x0" -le 1 ] && [ "$x1" -ge $((SW-2)) ]
  check $? "U4 upright: pinched out, the whole PC screen is a band in the middle" "rows $top to $bot, columns $x0 to $x1" "rows $top to $bot, columns $x0 to $x1"
  applog | tail -n +$((l+1)) | grep -q 'upright view whole zoom='; check $? "U4 upright: the log says the view is whole"
  panel_open; tapon "Fit"; sleep 0.8; closecard
  shot u4-fit; n=$(spots9 u4-fit); v=$(view)
  [ "$n" = 9 ] && isfilled "$v"; check $? "U4 upright: Fit brings back the filled view" "$n of 9 spots, $v" "$n of 9 spots, ${v:-no view line}"
  # U5: the controls are behind the handle.
  closecard; sleep 0.5
  seen "Controls" && ! screen_xml | grep -oE '<node [^>]*>' | grep 'content-desc="Controls"' | grep -qE "bounds=\"\[0,[0-9]+\]\[$SW,"
  check $? "U5 upright: a Controls handle, no bar across the screen"
  tapon "Controls"; sleep 0.9; shot u5-card; w=""
  for i in "End Session (hold)" "Automatic keyboard" Keyboard Copy Paste "Send File" Fit More Settings Microphone Close; do seen "$i" || w="$w $i,"; done
  seen "Trackpad" || seen "Touch" || w="$w Trackpad,"
  [ -z "$w" ]; check $? "U5 upright: the card shows End Session, every option and Close" "" "missing:$w"
  tapon "Close"; gonein "End Session (hold)" 6; check $? "U5 upright: Close hides the controls"
  # U6: typing upright.
  card "Keyboard"; sleep 2; shot u6-keys
  kt=$(keystop u6-keys); it=$(imetop); esc=$(pos "Esc")
  [ -n "$kt" ] && [ -n "$it" ] && [ -n "$esc" ] && seen "Tab" && [ "${esc#* }" -lt "$it" ] && [ "$kt" -lt "$it" ]
  check $? "U6 upright: the keys bar sits above the keyboard" "keys bar from $kt, keyboard from $it" "keys bar from ${kt:-?}, keyboard from ${it:-?}, Esc at ${esc:-nowhere}"
  n=0; for i in 15 50 85; do inpicture u6-keys $((SW*i/100)) $((SH*15/100)) && n=$((n+1)); done
  inpicture u6-keys $((SW/2)) $(( ${kt:-40} - 25 )) && n=$((n+1))
  [ "$n" = 4 ]; check $? "U6 upright: the picture shows above the keys bar" "$n of 4 spots" "$n of 4 spots"
  m=$(mark); slide $((SW/2-75)) $((SH*15/100)) $((SW/2+75)) $((SH*15/100)); sleep 1
  [ "$(pinput "$m" 'Pointer(Move|To)')" -gt 0 ] && [ "$(pinput "$m" '(Text|Key)')" = 0 ] && seen "Typed: "
  check $? "U6 upright: a slide above the keys moves the pointer and types nothing"
  tapon "Hide"; sleep 1.5; v=$(view); isfilled "$v"; check $? "U6 upright: closing the keyboard brings back the filled view" "$v" "${v:-no view line}"
  for i in 1 2 3 4 5; do slide $((SW/2)) $((SH*25/100)) $((SW/2)) $((SH*80/100)); done; sleep 0.5
  card "Keyboard"; sleep 2; shot u6-low; kt=$(keystop u6-low); v=$(view)
  t=$(vf "$v" area); t=${t#*x}; b=$(vf "$v" bottom)
  near "$t" "$kt" 2 && near "$b" "$kt" 2 && inpicture u6-low $((SW/2)) $(( kt - 25 ))
  check $? "U6 upright: pointer at the lower edge, the picture ends on the keys bar" "keys bar from $kt, $v" "keys bar from ${kt:-?}, ${v:-no view line}"
  sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 0.1 >/dev/null 2>&1; sleep 1
  v=$(view); b=$(vf "$v" bottom)
  [ "$(vf "$v" zoom)" = 1.00 ] && [ -n "$kt" ] && [ -n "$b" ] && [ "$b" -le $((kt + 2)) ]
  check $? "U6 upright: pinched out while typing, the whole picture stays above the keys bar" "keys bar from $kt, $v" "keys bar from ${kt:-?}, ${v:-no view line}"
  tapon "Hide"; sleep 1.5
  # U7: rotation.
  closecard; l=$(logn); m=$(mark)
  rot0="$(sh_ settings get system accelerometer_rotation | tr -d '\r') $(sh_ settings get system user_rotation | tr -d '\r')"
  turn; sleep 2.5; v=$(view); shot u7-sideways
  [ "$(vf "$v" zoom)" = 1.00 ] && near "$(vf "$v" tx)" 0 1 && near "$(vf "$v" ty)" 0 1 && [ "$(vf "$v" following)" = false ]
  check $? "U7 rotation: sideways shows the whole picture" "$v" "${v:-no view line}"
  sh_ settings put system user_rotation 0; sleep 2.5; shot u7-upright; n=$(spots9 u7-upright); v=$(view)
  [ "$n" = 9 ] && isfilled "$v"; check $? "U7 rotation: back upright it is filled" "$n of 9 spots, $v" "$n of 9 spots, ${v:-no view line}"
  card "Keyboard"; sleep 1.5; turn; sleep 2.5; sh_ settings put system user_rotation 0; sleep 2.5
  seen "Hide" && { tapon "Hide"; sleep 1.5; }
  closecard; v=$(view); isfilled "$v"; check $? "U7 rotation with the keyboard open: after closing it the view is filled" "$v" "${v:-no view line}"
  n=$(since $((m+1)) | grep -c ' connected\.'); w=$(crash)
  [ "$n" = 0 ] && [ -z "$w" ]; check $? "U7 rotation: the session stays connected, no crash" "" "$n new connections ${w:-}"
  # U8: switching modes keeps the view on the pointer.
  panel_open; tapon "Trackpad"; sleep 0.5; tapon "Touch"; sleep 0.5; closecard
  v=$(view); t0=$(vf "$v" tx); slide $((SW/2)) $((SH/2)) $((SW/2+400)) $((SH/2)) 600; sleep 1; v=$(view); t1=$(vf "$v" tx)
  [ "$(vf "$v" following)" = true ] && awk -v a="$t0" -v b="$t1" 'BEGIN { exit !(a != "" && b != "" && a - b > 200) }'
  check $? "U8 upright: after switching modes the view still follows the pointer" "tx $t0 to $t1" "tx ${t0:-?} to ${t1:-?}, ${v:-no view line}"
  # Measured, not judged: what a 300 px slide moves at the filled zoom, and the frames of a slow slide and of Fit.
  t0=$(vf "$(view)" tx); slide $((SW/2+150)) $((SH/2)) $((SW/2-150)) $((SH/2)) 600; sleep 1; v=$(view); t1=$(vf "$v" tx)
  awk -v a="$t0" -v b="$t1" -v z="$(vf "$v" zoom)" -v w="$SW" 'BEGIN { if (a != "" && z > 0) printf "a 300 px slide at zoom %s moved the pointer %.0f PC pixels (of 1920)\n", z, (b - a) / (z * w) * 1920 }' | tee "$W/measure.txt"
  sh_ dumpsys gfxinfo $PKG reset >/dev/null 2>&1; slide $((SW*75/100)) $((SH/2)) $((SW*25/100)) $((SH*40/100)) 2000; sleep 0.5
  say "2 s slide, filled: $(frames)" | tee -a "$W/measure.txt"
  panel_open; sh_ dumpsys gfxinfo $PKG reset >/dev/null 2>&1; tapon "Fit"; sleep 1; say "Fit slide: $(frames)" | tee -a "$W/measure.txt"
  tapon "Fit"; sleep 0.8; closecard
  handle_checks
}
# U9: only the handle's own box opens the controls; a tap right beside it goes to the PC (Touch mode, whole picture).
handle_checks() {
  local hl ht hr hb d x y m n l t1
  panel_open; tapon "Trackpad"; sleep 0.5; closecard
  sh_ am broadcast -a app.homeport.DEBUG_ZOOM -p $PKG --ef f 0.1 >/dev/null 2>&1; sleep 1
  read -r hl ht hr hb <<<"$(bounds Controls)"
  d=$(sh_ wm density | tr -d '\r' | awk 'END {print $NF}')
  if [ -z "${hb:-}" ] || [ -z "$d" ]; then bad "U9 upright: beside the handle" "no Controls handle or screen density found"
  else
    x=$(( hl - (2*d + 80) / 160 )); y=$(( (ht + hb) / 2 ))                    # 2 dp left of the handle's box
    m=$(mark); mine; sh_ input tap $x $y; sleep 1.5
    n=$(pinput "$m" 'Button \{ code: 272, pressed: true')
    ! seen "End Session (hold)" && [ "$n" -ge 1 ]
    check $? "U9 upright: a tap 2 dp left of the handle goes to the PC" "tap at $x $y, handle $hl $ht $hr $hb, $n clicks" "tap at $x $y, handle $hl $ht $hr $hb: $n clicks, controls $(seen "End Session (hold)" && echo opened || echo closed)"
    closecard
    mine; sh_ input tap $(( (hl + hr) / 2 )) $y; waitfor "End Session (hold)" 4
    check $? "U9 upright: a tap on the handle opens the controls"
    closecard
    # Dragging the handle still moves it, and does not open the controls.
    l=$(logn); mine; sh_ input swipe $(( hr - 10 )) $y $(( hr - 10 )) $(( y + 300 )) 600; sleep 1
    read -r _ t1 _ _ <<<"$(bounds Controls)"
    [ -n "$t1" ] && [ $(( t1 - ht )) -ge 200 ] && ! seen "End Session (hold)" && applog | tail -n +$((l+1)) | grep -q 'handle drag end'
    check $? "U9 upright: dragging the handle moves it" "top $ht to $t1" "top $ht to ${t1:-gone}"
    closecard; mine; sh_ input swipe $(( hr - 10 )) $(( y + 300 )) $(( hr - 10 )) $y 600; sleep 1
  fi
  # Back to Trackpad and the filled view for what follows.
  panel_open; tapon "Touch"; sleep 0.5; tapon "Fit"; sleep 0.8; closecard
  checks_016
}
# U10 to U12 (0.16): two-finger scrolling while zoomed, voice-typing keyboard inputType, and microphone pass-through.
checks_016() {
  local v0 v1 m n it var
  v0=$(view); m=$(mark)
  sh_ am broadcast -a app.homeport.DEBUG_TWO_SLIDE -p $PKG --ef dy -240 >/dev/null 2>&1; sleep 1
  v1=$(view); n=$(pinput "$m" 'Scroll \{')
  isfilled "$v0" && [ "$n" -gt 0 ] && near "$(vf "$v0" ty)" "$(vf "$v1" ty)" 2
  check $? "U10 upright: two-finger slide while zoomed scrolls the PC" "$n scroll events, ty $(vf "$v0" ty)->$(vf "$v1" ty)" "$n scroll events, $v0 -> $v1"

  card "Keyboard"; sleep 1.5
  it=$(sh_ dumpsys input_method 2>/dev/null | tr -d '\r' | grep -m1 -oE 'inputType=0x[0-9a-fA-F]+' | cut -d= -f2)
  var=$(python3 -c "v=int('${it:-0x90}',16); print(hex(v & 0xff0))" 2>/dev/null)
  [ -n "$it" ] && [ "$var" = "0x0" ]
  check $? "U11 keyboard: plain text inputType allows voice typing" "inputType=$it variation=$var" "inputType=${it:-none} variation=${var:-?}"
  tapon "Hide"; sleep 1

  sh_ pm grant $PKG android.permission.RECORD_AUDIO >/dev/null 2>&1
  m=$(mark); card "Microphone"; sleep 0.6; closecard; sleep 2
  seen "Mic on · tap to mute" && since $((m+1)) | grep -q 'test mic: start' && since $((m+1)) | grep -q 'test mic: packet'
  check $? "U12 microphone: turning Mic on starts Opus audio to the PC" "pill shown, start+packet logged" "pill=$(seen 'Mic on · tap to mute' && echo yes || echo no), log=$(since $((m+1)) | grep 'test mic:' | tr '\n' ';')"
  m=$(mark); tapon "Mic on · tap to mute"; sleep 1
  ! seen "Mic on · tap to mute" && since $((m+1)) | grep -q 'test mic: stop'
  check $? "U12 microphone: tapping the top bar mutes and stops Mic"
}

# ------------------------------------------------------------ before touching the device --
if [ -n "$TOOL" ]; then
  $TOOL who | grep -q '^free' || { echo "The $DEVNAME is in use by another session"; exit 3; }
  claude-station activity list 2>/dev/null | grep -qi "device:$DEVNAME" && { echo "Another session announced it is using the $DEVNAME"; exit 3; }
fi
if [ "$TARGET" = tab ]; then
  cur=$(focus)
  case "$cur" in *auncher*|*FallbackHome*|*NotificationShade*|*Keyguard*|*"=null"*|"") ;; *) echo "Someone may be using the tablet ($(echo "$cur" | grep -oE '[a-z][a-z0-9.]+/' | head -1)); not testing"; exit 3 ;; esac
fi

say "Building the test PC program and the test copy from $(git rev-parse --short HEAD)"
NDK=$(ls -d "$TC"/android-sdk/ndk/* | sort -V | tail -1)
mkdir -p "$BUILD"; rm -rf "$SRC"; mkdir -p "$SRC"
box() { distrobox enter homeport-build -- sh -c "export CARGO_TARGET_DIR='$BUILD/target' CARGO_BUILD_JOBS=12 ANDROID_NDK_HOME='$NDK'; cd '$PWD' && export PATH=\$HOME/.cargo/bin:\$PATH; $1" 2>&1 9>&- | sed -E '/^(Starting container|Installing basic|Setting up|Container Setup|Integrating|[[:space:]]*$)/d'; return "${PIPESTATUS[0]}"; }
box "cargo build --release -q -j12 -p homeport-host" || { echo "The test PC program didn't build"; exit 1; }
HOST_BIN=$BUILD/target/release/homeport
tar -C "$PWD" --exclude=build --exclude=.gradle --exclude=jniLibs -cf - android | tar -C "$SRC" -xf -
box "cargo ndk -t $ABI -P 26 -o '$SRC/android/app/src/main/jniLibs' build --release -q -p homeport-phone-core -j12" || { echo "The phone core didn't build"; exit 1; }
find "$SRC/android/app/src/main/jniLibs" -name '*.so' ! -name 'libhomeport_phone_core.so' -delete
( cd "$SRC/android" && echo "sdk.dir=$TC/android-sdk" > local.properties &&
  JAVA_HOME="$TC/jdk" ANDROID_HOME="$TC/android-sdk" ./gradlew :app:assembleDebug -PdevTwin -q --console=plain --max-workers=12 9>&- ) || { echo "The test copy didn't build"; exit 1; }
APK=$SRC/android/app/build/outputs/apk/debug/app-debug.apk
# The plain debug build installs as the owner's own app (since 2026-12-19); only the -PdevTwin copy may be tested.
aapt=$(ls "$TC"/android-sdk/build-tools/*/aapt2 2>/dev/null | sort -V | tail -1)
[ -z "$aapt" ] || "$aapt" dump packagename "$APK" 2>/dev/null | grep -qx "$PKG" || { echo "The test copy isn't $PKG; not installing it over the real app"; exit 1; }
[ -f "$APK" ] || { echo "No test copy was built"; exit 1; }

rm -rf "$T"; mkdir -p "$T/home/.config/homeport" "$T/bin"; : > "$T/host.log"
# The test PC must think KDE's virtual keyboard is Homeport's helper (so it tells phones about text focus)
# without touching the real KDE settings: a stand-in for kreadconfig6 that only the test PC sees.
printf '#!/bin/sh\necho /usr/share/applications/app.homeport.TextFocus.desktop\n' > "$T/bin/kreadconfig6"; chmod +x "$T/bin/kreadconfig6"
# PC actions (0.20): one that works (leaves a file behind) and one that fails. They run as systemd user
# units, which systemd only reads from the real ~/.config/systemd/user; the units are removed at the end.
printf '[{"id":"bt-mark","label":"Mark test","command":"/usr/bin/touch %s/action-ran","done":"Marked"},{"id":"bt-fail","label":"Fail test","command":"/usr/bin/false"},{"id":"bt-calm","label":"Calm mode","command":"/usr/bin/rm -f %s/mode-on","active_unless":"%s/mode-on"},{"id":"bt-busy","label":"Busy mode","command":"/usr/bin/touch %s/mode-on","active_if":"%s/mode-on"}]\n' "$T" "$T" "$T" "$T" "$T" > "$T/home/.config/homeport/actions.json"
mkdir -p "$HOME/.config/systemd/user" "$T/home/.config/systemd"; ln -s "$HOME/.config/systemd/user" "$T/home/.config/systemd/user"
printf '{"name":"Break Test PC","accept_connections":true,"use_relays":true,"notifications":false,"max_kbps":40000,"auto_update":false}\n' > "$T/home/.config/homeport/settings.json"
nic=$(ip route show default | awk '{print $5; exit}')   # the wired card the PC wakes by (enp7s0 since CachyOS)
mac=$(tr -d ':' < "/sys/class/net/$nic/address")
: > "$W/wake.log"
if [ "$TARGET" != emu ]; then      # the emulator's wake signals never reach this PC, so nothing to listen for
python3 -c '
import socket,select,sys,time
socks=[]
for p in (7,9):
    s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind(("0.0.0.0",p)); socks.append(s)
out=open(sys.argv[1],"a",buffering=1)
while True:
    for s in select.select(socks,[],[])[0]:
        d,a=s.recvfrom(2048); out.write("%s %s %d %s\n"%(time.strftime("%T"),a[0],s.getsockname()[1],d.hex()))
' "$W/wake.log" 2>/dev/null & listen_pid=$!
sleep 0.5
if ! kill -0 "$listen_pid" 2>/dev/null; then
  echo "Can't listen for wake signals on UDP 7/9 (see the top of this script)"
  [ "${ONLY:-}" = real ] || exit 1
  echo "(ONLY=real: going on without the wake step)"
fi
wake_ports_open() {   # firewalld or ufw (CachyOS, 2026-12-20); no firewall running counts as open
  if systemctl is-active -q firewalld 2>/dev/null; then firewall-cmd --query-port=7/udp && firewall-cmd --query-port=9/udp
  elif sudo -n ufw status 2>/dev/null | grep -q '^Status: active'; then
    local u; u=$(sudo -n ufw status); echo "$u" | grep -qE '^(7,9|9,7)/udp .*ALLOW' ||
      { echo "$u" | grep -qE '^7/udp .*ALLOW' && echo "$u" | grep -qE '^9/udp .*ALLOW'; }
  else true; fi; }
wake_ports_open >/dev/null 2>&1 || { echo "The PC's firewall blocks UDP 7/9, so the wake check can't hear the phone (see the top of this script)"; [ "${ONLY:-}" = real ] || exit 1; }
fi
start_host || { echo "The test PC didn't start"; tail -5 "$T/host.log"; exit 1; }
code=$(HOME="$T/home" HOMEPORT_CONTROL_SOCKET="$T/ctl.sock" timeout 10 "$HOST_BIN" pair 2>&1 | grep -oE 'homeport1:[^ ]+')
[ -n "$code" ] || { echo "The test PC gave no pairing code"; exit 1; }

# ------------------------------------------------------------------------- on the device --
if [ "$TARGET" = emu ]; then
  claude-station activity list >/dev/null 2>&1 && act=$(claude-station activity start --name "HomePort break test" --what "Testing HomePort on an emulator on this PC" --needs cpu --minutes 10 2>/dev/null | tail -1)
  emu_start
fi
[ -n "$TOOL" ] && { $TOOL claim "HomePort break test" >/dev/null; act=$(claude-station activity start --name "HomePort break test" --what "Testing HomePort on the $DEVNAME" --needs "device:$DEVNAME" --minutes 8 2>/dev/null | tail -1); }
on_device=1
DEVIP=$(sh_ ip -4 -o addr show wlan0 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -1)
wakes() { grep -c " ${DEVIP:-.*} [0-9]* ffffffffffff$mac" "$W/wake.log"; }   # wake signals from this device only
crash_since=$(sh_ date "'+%m-%d %H:%M:%S.000'" | tr -d '\r')
sh_ pm uninstall $PKG >/dev/null 2>&1
$A -s "$S" install -r "$APK" >/dev/null 2>&1 || finish "FAIL: the test copy didn't install"
# The test copy starts with "Confirm before waking a PC" and "Turn microphone on automatically" off:
# tests U1-U11 keep the top edge uncluttered and test manual mic in U12 before U13 enables autoMic. (The real app is untouched.)
printf '%s\n' '<?xml version="1.0" encoding="utf-8" standalone="yes" ?>' '<map><boolean name="confirmWake" value="false" /><boolean name="autoMic" value="false" /></map>' > "$W/prefs.xml"
$A -s "$S" push "$W/prefs.xml" /data/local/tmp/hp-prefs.xml >/dev/null 2>&1; rm -f "$W/prefs.xml"
sh_ "chmod 644 /data/local/tmp/hp-prefs.xml; run-as $PKG sh -c 'mkdir -p shared_prefs && cp /data/local/tmp/hp-prefs.xml shared_prefs/homeport.xml'; rm -f /data/local/tmp/hp-prefs.xml"
sh_ "run-as $PKG cat shared_prefs/homeport.xml" 2>/dev/null | grep -q confirmWake || finish "FAIL: couldn't prepare the test copy's settings"
if [ "$TARGET" = s25 ]; then
  S25_KEEP_SOUND=1 $H on "Claude" "HomePort break test (test copy)" 8 >/dev/null 2>&1
  # Notifications are paused for the run (owner, 2026-11-22), so a banner can't be tapped by mistake; put back at the end.
  zen0=$(sh_ settings get global zen_mode | tr -d '\r'); sh_ cmd notification set_dnd priority >/dev/null 2>&1
else
  sh_ dumpsys power | grep -q 'mWakefulness=Awake' || { asleep0=1; sh_ input keyevent KEYCODE_WAKEUP; sleep 1; sh_ dumpsys power | grep -q 'mWakefulness=Awake' || { sh_ input keyevent 26; sleep 1; }; }
  sh_ wm dismiss-keyguard >/dev/null 2>&1; sleep 0.5
  if sh_ dumpsys window | grep -q 'isKeyguardShowing=true'; then
    [ -n "${TAB_PATTERN:-}" ] || finish "FAIL: the $DEVNAME is locked (pass its pattern in TAB_PATTERN)"
    sh_ input swipe 600 1700 600 600 250; sleep 1.2
    read -r x1 y1 x2 y2 <<<"$(screen_xml | grep -oE '<node [^>]*lockPatternView[^>]*>' | grep -oE 'bounds="[^"]*"' | head -1 | grep -oE '[0-9]+' | tr '\n' ' ')"
    [ -n "${y2:-}" ] || finish "FAIL: couldn't find the $DEVNAME's pattern pad"
    cell=$(( (x2 - x1) / 3 )); cmd=""
    for k in $(seq 0 $(( ${#TAB_PATTERN} - 1 ))); do d=${TAB_PATTERN:$k:1}; cx=$(( x1 + cell/2 + ((d-1)%3)*cell )); cy=$(( y1 + cell/2 + ((d-1)/3)*cell ))
      if [ "$k" = 0 ]; then cmd="input motionevent DOWN $cx $cy"; else cmd="$cmd; input motionevent MOVE $(( (px0+cx)/2 )) $(( (py0+cy)/2 )); input motionevent MOVE $cx $cy"; fi; px0=$cx; py0=$cy; done
    sh_ "$cmd; input motionevent UP $cx $cy"; sleep 1.5
    sh_ dumpsys window | grep -q 'isKeyguardShowing=false' || finish "FAIL: the $DEVNAME didn't unlock"
  fi
fi

if [ "${SIDEWAYS:-}" = 1 ] && [ "$TARGET" != s25 ]; then
  rot0="$(sh_ settings get system accelerometer_rotation | tr -d '\r') $(sh_ settings get system user_rotation | tr -d '\r')"
  [ "$TARGET" = emu ] || turn
fi
note "Break test 1 of 10: opening the test copy and pairing"
for try in 1 2 3; do
  sh_ am start -W -n $PKG/app.homeport.MainActivity >/dev/null 2>&1
  for _ in 1 2 3 4 5 6; do focus | grep -q "$PKG" && break 2; sleep 0.5; done
done
# The emulator's home screen puts the rotation back to upright, so it is turned once the app is in front.
[ "$TARGET" = emu ] && [ "${SIDEWAYS:-}" = 1 ] && turn
[ "$TARGET" = s25 ] && { S25_KEEP_SOUND=1 $H guard $PKG >/dev/null 2>&1 & guard=$!; }
mine
if [ "$TARGET" = emu ]; then
  waitfor "Control your PC from here" 10
  if [ "${SIDEWAYS:-}" = 1 ]; then start_screen sideways
  else
    start_screen upright; turn; sleep 1; start_screen sideways
    sh_ settings put system user_rotation 0; sleep 1.5
  fi
fi
go "Add your PC" "Type the code instead"
go "Type the code instead" "Pairing code"
need android.widget.EditText -c; sleep 0.5
mine; sh_ input text "$code"; sleep 0.5
mine; sh_ input keyevent KEYCODE_ENTER
waitfor "You can now connect to it from anywhere." 25 || finish "FAIL: pairing didn't finish"
m=1; scrolltap "Connect now"
connected_since "$m" 25 || finish "FAIL: the phone didn't connect to the test PC"
sleep 2; tapon "Got it" && sleep 0.8
UP=""; upright && UP=1
ok "Pair and connect" "$([ -n "$UP" ] && echo upright || echo sideways)"
[ "$TARGET" = emu ] && [ "${SIDEWAYS:-}" = 1 ] && [ -n "$UP" ] && finish "FAIL: asked to run sideways, but the emulator stayed upright"
read -r SW SH <<<"$(sh_ dumpsys window displays | grep -m1 -oE 'cur=[0-9]+x[0-9]+' | cut -d= -f2 | tr x ' ')"
px=$((SW/2)); py=$((SH/2))   # the middle of the picture, both ways up

# ONLY=home: the start screen (checked above) and the PC's card, for a quick answer while working on them.
if [ "${ONLY:-}" = home ]; then
  card "End Session (hold)" -h; sleep 1.5
  waitfor "PC actions" 25; check $? "An online PC with actions shows the PC actions button"
  home_card
  finish "home screen checks done"
fi

# ONLY=real (with REAL_PC=1): just pair, then the real-PC part; for re-checking this PC's side quickly. No pass is recorded.
if [ "${ONLY:-}" = real ]; then
  card "End Session (hold)" -h; sleep 1.5
  real_pc
  finish "real-PC check done (not a full run)"
fi

note "Break test 2 of 10: the controls"
way=Sideways; [ -n "$UP" ] && way=Upright
n=0; for _ in 1 2 3 4 5 6; do tapon "Controls" && sleep 0.5 && seen "End Session (hold)" && tapon "Close" && sleep 0.5 && n=$((n+1)); done
[ "$n" = 6 ]; check $? "$way: panel opens and closes 6 times" "" "$n of 6"
shot session

note "Break test 3 of 10: taps"
clicks $px $py 20; [ "$N" -ge 20 ]; check $? "20 fast taps on the picture" "$N clicks" "only $N clicks"
if [ -n "$UP" ]; then clicks $px $((SH*85/100)) 3; [ "$N" -ge 3 ]; check $? "Upright taps low on the screen" "$N" "$N of 3"; fi
panel_open; for _ in 1 2 3 4 5 6; do tapon "Trackpad" || tapon "Touch" || { panel_open; tapon "Trackpad" || tapon "Touch"; }; sleep 0.3; done
tapon "Close"; sleep 0.6
clicks $px $py 2; [ "$N" -ge 2 ]; check $? "Taps after switching modes 6 times" "" "$N of 2"

note "Break test 4 of 10: typing"
card "Keyboard"; sleep 1
m=$(mark); mine; sh_ input text "break%stest"; sleep 1.5
seen "Typed: break test"; check $? "Typed strip shows the text"
k=$(since "$m" | grep -cE 'test input: (Text|Key)'); [ "$k" -gt 0 ]; check $? "Typing reached the PC" "$k key events"
shot typing
tapon "Hide"; sleep 1

note "Break test 5 of 10: the keyboard opens by itself"
panel_open; seen "Automatic keyboard" || { panel_open; seen "Automatic keyboard"; }; check $? "Automatic keyboard button is in the controls"
tf true;  waitfor "Hide" 4; check $? "A text box getting focus opens the keyboard"
tf false; gonein "Hide" 8; check $? "Losing focus closes a keyboard that opened by itself"
card "Keyboard"; sleep 1; tf true; sleep 0.6; tf false; sleep 1.5
seen "Hide"; check $? "A keyboard opened by hand stays open when focus is lost"
tapon "Hide"; sleep 1
card "Automatic keyboard"; sleep 0.5; tf true; sleep 2
seen "Hide"; r=$?; [ "$r" = 1 ]; check $? "With the button off nothing opens"
tf false; sleep 0.5; tapon "Hide"; sleep 0.5
card "Automatic keyboard"; sleep 0.5

note "Break test 6 of 10: the PC disappears and comes back"
stop_host
r=1; for i in $(seq 1 40); do seen "Connection lost. Reconnecting to Break Test PC…" && { r=0; break; }; mine; sleep 1; done
shot reconnecting; check $r "PC gone: the app says so" "within $i s" "no word of it after 40 s"
# It tries by itself for two minutes (tools/real-use-test.py ... net checks that it comes back), then it asks.
r=1; t0=$SECONDS; while [ $((SECONDS - t0)) -lt 150 ]; do seen "Try again" && { r=0; break; }; mine; sleep 1; done
shot disconnected; check $r "PC gone for longer: the app stops trying and offers Try again" "after $((SECONDS - t0)) s more" "no Try again after 150 s more"
start_host; m=$(mark); tapon "Try again"
connected_since "$m" 25; check $? "Try again reconnects" "${SECS:-?} s"
sleep 2; clicks $px $py 2; [ "$N" -ge 2 ]; check $? "Taps after reconnecting" "" "$N of 2"

if [ -n "$UP" ]; then
  note "Break test 7 of 10: upright, the picture fills the screen"
  upright_checks
fi

note "Break test 8 of 10: End Session, and a text box that already had focus"
card "End Session (hold)" -h; sleep 1.5
tf true; sleep 0.5
m=$(mark); need "Break Test PC"
connected_since "$m" 25; check $? "End Session, then reconnect from the list"
sleep 3; seen "Hide"; r=$?; [ "$r" = 1 ]; check $? "Connecting to a PC with a focused text box doesn't pop the keyboard up"
mine; sh_ input tap $px $py; waitfor "Hide" 4; check $? "The first tap then opens the keyboard"
tf false; gonein "Hide" 8; check $? "and it closes when the box loses focus"
card "End Session (hold)" -h; sleep 1.5
if [ -n "$UP" ]; then
  sh_ pm grant $PKG android.permission.RECORD_AUDIO >/dev/null 2>&1
  need "Settings"; sleep 0.6
  for _ in 1 2 3; do
    seen "Turn microphone on automatically" && break
    mine; sh_ input swipe $((SW/2)) $((SH*4/5)) $((SW/2)) $((SH/3)) 250; sleep 0.6
  done
  need "Turn microphone on automatically"; sleep 0.3
  need "Back"; sleep 0.6
  m=$(mark); need "Break Test PC"
  connected_since "$m" 25; check $? "U13 auto-mic: reconnecting with setting on works" "${SECS:-?} s"
  sleep 2
  seen "Mic on · tap to mute" && since $((m+1)) | grep -q 'test mic: start' && since $((m+1)) | grep -q 'test mic: packet'
  check $? "U13 auto-mic: microphone turns on automatically at connect" "pill shown, start+packet logged" "pill=$(seen 'Mic on · tap to mute' && echo yes || echo no), log=$(since $((m+1)) | grep 'test mic:' | tr '\n' ';')"
  m=$(mark); tapon "Mic on · tap to mute"; sleep 1
  ! seen "Mic on · tap to mute" && since $((m+1)) | grep -q 'test mic: stop'
  check $? "U13 auto-mic: tapping top bar mutes auto-started mic"
  card "End Session (hold)" -h; sleep 1.5
fi

note "Break test 9 of 10: hold the icon to wake (test PC switched off)"
stop_host
waitfor "Asleep or off" 30; check $? "Card shows the PC as asleep"
shot card-asleep
ic=$(pos "Wake PC (hold)")
if [ -n "$ic" ]; then
  if [ "$TARGET" = emu ]; then
    why="its broadcasts don't leave it, and this PC doesn't listen on UDP 7 and 9 for it"
    noemu "Wake signal" "$why"
    noemu "A 1 s hold sends nothing" "$why"
    noemu "A 3 s hold sends the wake signal" "$why"
    noemu "The wake signal is sent again while waiting" "$why"
    mine; sh_ input swipe $ic $ic 3300; sleep 4     # still hold it, as a person would, so the app waits for the PC
  else
    : > "$W/wake.log"; mine; sh_ input swipe $ic $ic 1000; sleep 2
    [ "$(wakes)" = 0 ]; check $? "A 1 s hold sends nothing" "" "it woke the PC"
    : > "$W/wake.log"; mine; t0=$(date +%s.%N); sh_ input swipe $ic $ic 3300
    for _ in $(seq 1 20); do [ "$(wakes)" -gt 0 ] && break; sleep 0.25; done
    t1=$(date +%s.%N); w=$(wakes)
    [ "$w" -gt 0 ]; check $? "A 3 s hold sends the wake signal" "$w packets, first $(awk "BEGIN{printf \"%.1f\", $t1-$t0-3.3}") s after the hold" "no wake signal for this PC's network card reached the PC"
    sleep 4; w2=$(wakes); [ "$w2" -gt "$w" ]; check $? "The wake signal is sent again while waiting" "$w2 packets after 4 s"
  fi
  m=$(mark); start_host
  connected_since "$m" 30; check $? "When the PC is back the app connects by itself" "${SECS:-?} s"
  sleep 2; card "End Session (hold)" -h; sleep 2
  waitfor "Online" 25; check $? "Card shows Online"
else bad "Hold to wake" "no wake icon on the card"; fi

note "Break test 9b: PC actions on the card"
waitfor "PC actions" 15; check $? "An online PC with actions shows the PC actions button"
if seen "PC actions"; then
  shot card-actions
  [ "$TARGET" = emu ] && home_card
  need "PC actions"; waitfor "Mark test" 5 && seen "Fail test"; check $? "The button lists the PC's actions"
  need "Mark test"; waitfor "Marked" 20 && [ -e "$T/action-ran" ]; check $? "Running one works and says so" "" "dialog=$(seen Marked && echo yes || echo no) ran=$([ -e "$T/action-ran" ] && echo yes || echo no)"
  need "OK"; sleep 0.6
  need "PC actions"; need "Fail test"; waitfor "Fail test didn't work" 20; check $? "A failing one says it didn't work"
  shot action-failed
  need "OK"; sleep 0.6
  gonein "OK" 4; check $? "The result closes with OK"

  note "Break test 9c: PC actions and Settings in the controls"
  rm -f "$T/action-ran"
  m=$(mark); need "Break Test PC"
  connected_since "$m" 25; check $? "Connects for the controls check" "${SECS:-?} s"
  sleep 1.5; panel_open; sleep 0.8; shot controls
  seen "PC mode" && seen "More" && seen "Settings" && seen "Copy"; check $? "The controls show the PC mode toggle, More, Settings and Copy"
  rm -f "$T/mode-on"; card "PC mode"; for _ in $(seq 1 40); do [ -e "$T/mode-on" ] && break; sleep 0.5; done
  [ -e "$T/mode-on" ]; check $? "The PC mode toggle switches to the other mode"
  sleep 1.5; card "PC mode"; for _ in $(seq 1 40); do [ -e "$T/mode-on" ] || break; sleep 0.5; done
  [ ! -e "$T/mode-on" ]; check $? "and back again"
  sleep 1.5; card "More"; waitfor "Mark test" 5 && seen "Help"; check $? "More lists the other actions and Help"
  need "Mark test"; for _ in $(seq 1 40); do [ -e "$T/action-ran" ] && break; sleep 0.5; done
  [ -e "$T/action-ran" ]; check $? "An action runs from More"
  sleep 1; card "Settings"; waitfor "Picture quality" 5 && seen "Pointer speed"; check $? "Settings opens inside the session"
  shot session-settings
  tapon "Close"; sleep 0.8; gonein "Picture quality" 4; check $? "Settings closes back to the PC"
  card "End Session (hold)" -h; sleep 2
fi

if [ "${REAL_PC:-}" = 1 ]; then
  case "$TARGET" in s8|emu) real_pc ;; *) bad "Real PC check" "only with TARGET=s8 or TARGET=emu" ;; esac
fi
note "Break test 10 of 10: finishing"
finish "break test done"
