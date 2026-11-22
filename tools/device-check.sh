#!/usr/bin/env bash
# Checks the phone app on the S8 against a test copy of the PC program (test picture,
# taps only logged, so the real PC is untouched). Passes when:
#   - a tap reaches the PC as a left click (Trackpad and Touch mode),
#   - the controls panel opens from the handle and End Session can be reached.
# On success it records the commit, which tools/release.sh requires before publishing.
# Run: tools/device-check.sh   (builds what it needs; about 2-4 minutes)
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.local/bin:$PATH"
S=988e97324833353158
sha=$(git rev-parse HEAD)
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "Commit your changes first: the check is recorded per commit"; exit 1; }
WORK="$HOME/.cache/homeport/device-check"
T="$WORK/testpc"
export CARGO_TARGET_DIR="$WORK/target"
mkdir -p "$WORK"
host_pid=""
act=""
cleanup() {
  [ -n "$host_pid" ] && kill -9 "$host_pid" 2>/dev/null || true
  adb -s $S uninstall app.homeport >/dev/null 2>&1 || true
  s8 key home >/dev/null 2>&1 || true
  s8 release >/dev/null 2>&1 || true
  [ -n "${act:-}" ] && claude-station activity stop "$act" >/dev/null 2>&1 || true
  rm -rf "$T" "$CARGO_TARGET_DIR"
}
trap cleanup EXIT
fail() { echo "FAILED: $*"; s8 shot "$WORK/failure.png" >/dev/null 2>&1 && echo "Screenshot: $WORK/failure.png"; exit 1; }

s8 who | grep -q '^free' || { echo "The S8 is in use by another session"; exit 3; }
if claude-station activity list 2>/dev/null | grep -qi 'device:s8'; then
  echo "Another session has announced it is using the S8:"; claude-station activity list | grep -i 'device:s8'; exit 3
fi
s8 claim "HomePort device check" >/dev/null
act=$(claude-station activity start --name "HomePort device check" --what "Checking HomePort taps and controls" --needs device:S8 --minutes 10 2>/dev/null | tail -1 || true)
adb -s $S shell media volume --stream 3 --set 0 >/dev/null 2>&1 || true

echo "== Building the test PC program and the phone app"
distrobox enter homeport-build -- sh -c "cd '$PWD' && CARGO_TARGET_DIR='$CARGO_TARGET_DIR' ~/.cargo/bin/cargo build --release -q -j16 -p homeport-host"
tools/build-android.sh >/dev/null
apk=android/app/build/outputs/apk/release/app-release.apk

echo "== Starting the test PC"
rm -rf "$T"; mkdir -p "$T/home/.config/homeport"
printf '{"name":"Test PC (device check)","accept_connections":true,"use_relays":true,"notifications":false,"max_kbps":40000,"auto_update":false}\n' > "$T/home/.config/homeport/settings.json"
B="$CARGO_TARGET_DIR/release/homeport"
HOME="$T/home" HOMEPORT_TEST_PATTERN=1 HOMEPORT_NO_TRAY=1 RUST_LOG=info setsid "$B" run > "$T/host.log" 2>&1 < /dev/null &
host_pid=$!
for _ in $(seq 1 30); do grep -q 'waiting for phones' "$T/host.log" && break; sleep 1; done
grep -q 'waiting for phones' "$T/host.log" || fail "the test PC didn't start"

echo "== Pairing the S8"
adb -s $S uninstall app.homeport >/dev/null 2>&1 || true
s8 install "$apk" >/dev/null
s8 wake >/dev/null
adb -s $S shell am start -W -n app.homeport/.MainActivity >/dev/null
s8 waitfor 'Add your PC' 15 >/dev/null || fail "home screen didn't show 'Add your PC'"
s8 tap 'Add your PC' >/dev/null; s8 waitfor 'Type the code instead' 10 >/dev/null || fail "no 'Type the code instead'"
s8 tap 'Type the code instead' >/dev/null; sleep 1
code=$(HOME="$T/home" timeout 10 "$B" pair 2>&1 | grep -oE 'homeport1:[^ ]+')
field=$(s8 ui | awk '/EditText/ {print $3; exit}')
[ -n "$field" ] || fail "no code box"
s8 tap ${field/,/ } >/dev/null
s8 type "$code" >/dev/null; sleep 1
s8 key back >/dev/null; sleep 1
s8 scroll down >/dev/null; sleep 1
s8 tap 'Pair' >/dev/null
s8 waitfor 'Connect now' 30 >/dev/null || fail "pairing didn't finish"

echo "== Connecting and tapping"
s8 tap 'Connect now' >/dev/null
for _ in $(seq 1 30); do grep -q 'S8\|Galaxy.*connected' "$T/host.log" && break; sleep 1; done
sleep 3
s8 find 'Got it' | grep -q 'Got it' && s8 tap 'Got it' >/dev/null && sleep 1
taps() { local n; n=$(wc -l < "$T/host.log"); s8 tap 700 360 >/dev/null; sleep 2
  tail -n +"$n" "$T/host.log" | grep -q 'Button { code: 272, pressed: true }' && tail -n +"$n" "$T/host.log" | grep -q 'Button { code: 272, pressed: false }'; }
taps || fail "a tap in Trackpad mode didn't reach the PC as a click"
s8 tap Controls >/dev/null; s8 waitfor 'End Session' 5 >/dev/null || fail "the handle didn't open the panel"
mode=$(s8 ui --all | grep -oE "TextView '(Touch|Trackpad)'" | head -1)
s8 tap "$(sed "s/^[^']*'\([^']*\)'.*/\1/" <<<"$mode")" >/dev/null 2>&1 || s8 tap 1208 260 >/dev/null
s8 swipe 960 480 960 120 400 >/dev/null; sleep 1
s8 find 'End Session' | grep -q 'End Session' || fail "End Session can't be reached in the panel"
s8 find 'Help' | grep -q 'Help' || fail "Help can't be reached in the panel"
s8 key back >/dev/null; sleep 1
s8 find 'End Session' | grep -q 'End Session' && fail "Back didn't close the panel"
taps || fail "a tap in the other mode didn't reach the PC as a click"

mkdir -p "$HOME/.cache/homeport/checked"
echo "$(date -Is) S8 device check passed" > "$HOME/.cache/homeport/checked/$sha"
echo "PASSED for $sha"
