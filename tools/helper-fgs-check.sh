#!/usr/bin/env bash
# Regression check for the Wake Helper (regressions.md row 34): opening the app after
# Android took away the service's foreground status must not end the app 30 s later.
#
#   tools/helper-fgs-check.sh <helper.apk> [adb serial, default emulator-5584]
#
# Needs an Android 14 emulator (the homeport-tv34 device). Never point it at the real TV:
# it reinstalls the app and changes one of its app settings for a moment. Start the emulator with:
#   SDK=~/.local/share/homeport-toolchain/android-sdk; ANDROID_SDK_ROOT=$SDK ANDROID_HOME=$SDK \
#     $SDK/emulator/emulator -avd homeport-tv34 -port 5584 -no-window -no-audio -no-boot-anim -no-snapshot -read-only
# and stop it with: adb -s emulator-5584 emu kill
# Exit 0 = the app survived and is in the foreground state; 1 = it did not;
# 3 = the starting state (helper alive as a plain background service) was not reached.
set -euo pipefail
APK=${1:?usage: helper-fgs-check.sh <helper.apk> [serial]}
S=${2:-emulator-5584}
PKG=app.homeport.wakehelper
case "$S" in emulator-*) ;; *) echo "refusing: $S is not an emulator"; exit 2 ;; esac
a() { adb -s "$S" "$@"; }
fg() { a shell dumpsys activity services "$PKG" | grep -c 'isForeground=true' || true; }
rec() { a shell dumpsys activity services "$PKG" | grep -c 'ServiceRecord{.*HelperService' || true; }

a uninstall "$PKG" >/dev/null 2>&1 || true
a install -r -g "$APK" >/dev/null
a logcat -b crash -c
echo "1. open the app once (a new install stays asleep until then), then update it in place:"
echo "   Android restarts the helper in the background, with no screen, as after an update on the TV"
a shell am start -W -n "$PKG/.MainActivity" >/dev/null
sleep 3
a install -r -g "$APK" >/dev/null
for _ in $(seq 1 20); do [ "$(fg)" != 0 ] && break; sleep 1; done
echo "   pid $(a shell pidof "$PKG" || echo none), foreground lines: $(fg)"
echo "2. have Android take the foreground status away"
a shell cmd appops set "$PKG" RUN_ANY_IN_BACKGROUND ignore
sleep 3
before=$(fg)
a shell cmd appops set "$PKG" RUN_ANY_IN_BACKGROUND allow
pid0=$(a shell pidof "$PKG" || true)
records=$(rec)
echo "   pid ${pid0:-none}, service records: $records, foreground lines: $before"
if [ "$before" != 0 ]; then
  echo "NOT REPRODUCED: the service kept its foreground status, so this run proves nothing."
  exit 3
fi
if [ -z "$pid0" ] || [ "$records" = 0 ]; then
  echo "NOT REPRODUCED: the helper is not running as a plain background service (Android stopped it),"
  echo "so opening the app would start a new one and this run proves nothing."
  a shell dumpsys activity services "$PKG" | head -20
  exit 3
fi
echo "3. open the app again and wait 35 s"
a shell am start -W -n "$PKG/.MainActivity" >/dev/null
sleep 35
pid=$(a shell pidof "$PKG" || true)
crash=$(a logcat -b crash -d | grep -c "$PKG" || true)
after=$(fg)
echo "   pid ${pid:-none}, crash log lines: $crash, foreground lines: $after"
a logcat -b crash -d | grep -m3 -E 'ForegroundService|Exception' || true
if [ -n "$pid" ] && [ "$pid" = "$pid0" ] && [ "$crash" = 0 ] && [ "$after" != 0 ]; then
  echo "PASS: the same app process is still running and in the foreground state."
else
  echo "FAIL: the app was ended or is not in the foreground state."
  exit 1
fi
