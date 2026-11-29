#!/usr/bin/env bash
# Watches this PC's own Homeport window while it shows another PC. Read only: it sends
# nothing to either PC and moves no pointer.
#   tools/pc-window-watch.sh            waits (WAIT s, default 600) for the window to connect,
#                                       then records for DUR s (default 30)
# Output: ~/.cache/homeport/pc-pointer/window-watch-<HHMM>.txt
#   - the decoder's command line (graphics card or processor)
#   - which graphics driver the window has loaded (llvmpipe = drawn by the processor)
#   - processor use of every thread of the window and of its decoder, once a second
#   - how many pictures a second the decoder hands over (bytes read by the window / picture size)
set -u
WAIT=${WAIT:-600}; DUR=${DUR:-30}
W=$HOME/.cache/homeport/pc-pointer; mkdir -p "$W"
dec=""
for _ in $(seq 1 "$WAIT"); do
  for p in $(pgrep -x ffmpeg); do
    args=$(tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null)
    par=$(ps -o ppid= -p "$p" | tr -d ' ')
    case "$args" in *"-f rawvideo -pix_fmt rgba"*) [ "$(cat "/proc/$par/comm" 2>/dev/null)" = homeport-app ] && dec=$p && app=$par && break ;; esac
  done
  [ -n "$dec" ] && break
  sleep 1
done
[ -n "$dec" ] || { echo "No Homeport window connected to another PC within $WAIT s"; exit 3; }
OUT=$W/window-watch-$(date +%H%M).txt
{
  echo "started $(date +%T): window pid $app, decoder pid $dec"
  echo "decoder: $(tr '\0' ' ' < "/proc/$dec/cmdline")"
  size=$(tr '\0' '\n' < "/proc/$dec/cmdline" | grep -A1 -x -- '-s' | tail -1)
  echo "picture: $size"
  echo "graphics libraries loaded by the window:"
  grep -oE '[^/]*(iris|radeonsi|llvmpipe|swrast|gallium|vulkan_intel|vulkan_radeon|vulkan_lvp|libEGL|libwayland-client|libX11\.so)[^/ ]*' "/proc/$app/maps" | sort -u | sed 's/^/  /'
  echo "threads named llvmpipe: $(cat /proc/$app/task/*/comm 2>/dev/null | grep -c llvmpipe)"
  tr '\0' '\n' < "/proc/$app/environ" 2>/dev/null | grep -E '^(WAYLAND_DISPLAY|DISPLAY|MESA|DRI_PRIME|LIBVA|XDG_SESSION_TYPE)' | sed 's/^/  env /'
  w=${size%x*}; h=${size#*x}; bytes=$((w * h * 4))
  rb() { awk '/^rchar/{print $2}' "/proc/$1/io" 2>/dev/null; }
  echo "second: pictures handed to the window | busiest threads (percent of one core)"
  prev=$(rb "$app")
  for i in $(seq 1 "$DUR"); do
    busy=$(top -H -b -d 1 -n 2 -p "$app,$dec" 2>/dev/null | awk '/^top/{n++} n==2 && $1 ~ /^[0-9]+$/ && $9+0 >= 3 {printf "%s=%s ", $12, $9}')
    [ -d "/proc/$dec" ] || { echo "the window disconnected at $(date +%T)"; break; }
    now=$(rb "$app"); echo "$i: $(( (now - prev) / bytes )) | $busy"; prev=$now
  done
  echo "ended $(date +%T)"
} > "$OUT" 2>&1
echo "$OUT"
