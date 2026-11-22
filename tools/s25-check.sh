#!/bin/bash
# Ask the owner for express consent before EVERY run (s25.md). One-go S25 check of the HomePort phone app (the .dev test copy, installed beside the owner's app,
# removed afterwards) against a test PC (test picture, taps only logged; the real PC is untouched).
# Never changes the S25's volume. Stops the moment another app comes to the front.
# Needs: android/app/build/outputs/apk/debug/app-debug.apk and a built test PC program in $HOST_BIN.
set -u
cd "$(dirname "$0")/.."
A=$HOME/Android/platform-tools/adb
S=$($A devices -l | awk '/SM_S938U/ && /adb-tls-connect/ {print $1; exit}')
H=$HOME/.local/bin/s25-hands-off
PKG=app.homeport.dev
HOST_BIN=${HOST_BIN:-$HOME/.cache/homeport/target-s25/release/homeport}
T=$HOME/.cache/homeport/s25-testpc
[ -n "$S" ] || { echo "The S25 isn't connected over Wi-Fi debugging"; exit 1; }
sh_() { $A -s "$S" shell "$@"; }
note() { S25_KEEP_SOUND=1 $H note "$1" >/dev/null 2>&1; echo "$(date +%T) $1"; }
focus() { sh_ dumpsys window | grep -m1 mCurrentFocus; }
host_pid=""
finish() {
  case "$1" in FAIL*) $A -s "$S" pull /sdcard/hp.xml "$HOME/.cache/homeport/s25-fail.xml" >/dev/null 2>&1;; esac
  sh_ rm -f /sdcard/hp.xml >/dev/null 2>&1
  sh_ am start -n com.anthropic.claude/.mainactivity.MainActivity >/dev/null 2>&1
  S25_KEEP_SOUND=1 $H off >/dev/null 2>&1
  [ -n "$guard" ] && kill "$guard" 2>/dev/null
  sh_ pm uninstall $PKG >/dev/null 2>&1
  [ -n "$host_pid" ] && kill -9 "$host_pid" 2>/dev/null
  rm -rf "$T"
  echo "$(date +%T) RESULT: $1"
  exit 0
}
guard=""
mine() { $H released 2>/dev/null | grep -qi yes && finish "stopped: you took the phone back"; focus | grep -q "$PKG" || finish "stopped: another app was in front ($(focus | grep -oE '[a-z.]+/' | head -1))"; }
# Center of the first element whose text or description is exactly $1 (or class $1 with -c).
pos() {
  local t; t=$(printf '%s' "$1" | sed 's/[][\\.*^$()+?{}|]/\\&/g')
  local attr='(text|content-desc)="'"$t"'"'; [ "${2:-}" = -c ] && attr='class="'"$t"'"'
  sh_ "uiautomator dump /sdcard/hp.xml >/dev/null 2>&1; grep -oE '<node [^>]*>' /sdcard/hp.xml" | grep -E "$attr" | head -1 |
    grep -oE 'bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | grep -oE '[0-9]+' | tr '\n' ' ' | awk '{if (NF==4) print int(($1+$3)/2), int(($2+$4)/2)}'
}
tapon() { local p; mine; p=$(pos "$@"); [ -n "$p" ] || finish "FAIL: couldn't find '$1' on the screen"; sh_ input tap $p; }
waitfor() { for _ in $(seq 1 "$2"); do [ -n "$(pos "$1")" ] && return 0; sleep 1; done; return 1; }
clicks() { local n; n=$(wc -l < "$T/host.log"); mine; sh_ input tap "$1" "$2"; sleep 1.5
  tail -n +"$n" "$T/host.log" | grep -q 'Button { code: 272, pressed: true }' && tail -n +"$n" "$T/host.log" | grep -q 'Button { code: 272, pressed: false }'; }

# ---- prepared off the phone (built from this exact commit) ----
export CARGO_TARGET_DIR=$HOME/.cache/homeport/target-s25
distrobox enter homeport-build -- sh -c "cd '$PWD' && CARGO_TARGET_DIR='$CARGO_TARGET_DIR' ~/.cargo/bin/cargo build --release -q -j16 -p homeport-host" || { echo "RESULT: the test PC program didn't build"; exit 1; }
HOST_BIN=$CARGO_TARGET_DIR/release/homeport
tools/build-android.sh >/dev/null || { echo "RESULT: the phone app didn't build"; exit 1; }
(cd android && JAVA_HOME=$HOME/.local/share/homeport-toolchain/jdk ANDROID_HOME=$HOME/.local/share/homeport-toolchain/android-sdk ./gradlew :app:assembleDebug -q --console=plain) || { echo "RESULT: the test copy didn't build"; exit 1; }
rm -rf "$T"; mkdir -p "$T/home/.config/homeport"
printf '{"name":"Test PC (S25 check)","accept_connections":true,"use_relays":true,"notifications":false,"max_kbps":40000,"auto_update":false}\n' > "$T/home/.config/homeport/settings.json"
HOME="$T/home" HOMEPORT_TEST_PATTERN=1 HOMEPORT_NO_TRAY=1 RUST_LOG=info setsid "$HOST_BIN" run > "$T/host.log" 2>&1 < /dev/null &
host_pid=$!
for _ in $(seq 1 30); do grep -q 'waiting for phones' "$T/host.log" && break; sleep 1; done
code=$(HOME="$T/home" timeout 10 "$HOST_BIN" pair 2>&1 | grep -oE 'homeport1:[^ ]+')
[ -n "$code" ] || { kill -9 $host_pid; echo "RESULT: the test PC didn't give a pairing code"; exit 1; }
$A -s "$S" install -r android/app/build/outputs/apk/debug/app-debug.apk >/dev/null || { kill -9 $host_pid; echo "RESULT: install failed"; exit 1; }

# ---- on the phone, in one go ----
S25_KEEP_SOUND=1 $H on "Claude" "Checking HomePort taps (test copy)" 3 >/dev/null 2>&1
note "Step 1 of 4: opening the HomePort test copy"
sh_ am start -W -n $PKG/app.homeport.MainActivity >/dev/null 2>&1
S25_KEEP_SOUND=1 $H guard $PKG >/dev/null 2>&1 & guard=$!
sleep 1; mine
note "Step 2 of 4: pairing with the test PC"
tapon "Add your PC"; sleep 0.8
tapon "Type the code instead"; sleep 0.8
tapon android.widget.EditText -c; sleep 0.5
mine; sh_ input text "$code"; sleep 0.5
mine; sh_ input swipe 720 1000 720 300 300; sleep 0.6
tapon "Pair"
waitfor "Connect now" 25 || finish "FAIL: pairing didn't finish"
note "Step 3 of 4: connecting and tapping"
tapon "Connect now"
for _ in $(seq 1 20); do grep -q ' connected\.' "$T/host.log" && break; sleep 1; done
sleep 2; [ -n "$(pos "Got it")" ] && tapon "Got it" && sleep 0.8
read W Hh <<<"$(sh_ wm size | tail -1 | grep -oE '[0-9]+x[0-9]+' | tr x ' ')"
cx=$(( (W>Hh?W:Hh) / 2 )); cy=$(( (W<Hh?W:Hh) / 2 ))
clicks $cx $cy && r1=ok || r1=FAIL
note "Step 4 of 4: controls panel and Touch mode"
tapon "Controls"; sleep 0.8
[ -n "$(pos "End Session")" ] && r2=ok || r2=FAIL
sh_ screencap -p /sdcard/hp.png && $A -s "$S" pull /sdcard/hp.png "$HOME/.cache/homeport/s25-panel.png" >/dev/null 2>&1; sh_ rm -f /sdcard/hp.png
tapon "Trackpad"; sleep 0.5
tapon "Close"; sleep 0.8
clicks $cx $cy && r3=ok || r3=FAIL
tapon "Controls"; sleep 0.8
tapon "End Session"; sleep 1
if [ "$r1$r2$r3" = okokok ] && [ -z "$(git status --porcelain --untracked-files=no)" ]; then
  mkdir -p "$HOME/.cache/homeport/checked"; echo "$(date -Is) S25 check passed" > "$HOME/.cache/homeport/checked/$(git rev-parse HEAD)"
fi
finish "tap in Trackpad mode: $r1; End Session reachable: $r2; tap in Touch mode: $r3"
