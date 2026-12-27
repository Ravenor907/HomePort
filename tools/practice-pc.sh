#!/bin/bash
# The practice PC: a complete KDE desktop nobody sees, in a sealed box, for trying Homeport on real programs
# (real windows, clipboard, files and sound) without touching the desktop this PC's owner uses.
#
#   tools/practice-pc.sh build        builds the PC programs and the test copy of the phone app from this folder
#   tools/practice-pc.sh build pc     only the PC programs and the test client
#   tools/practice-pc.sh start        starts the desktop with this folder's Homeport in it (a clean one every time)
#   tools/practice-pc.sh stop         ends it
#   tools/practice-pc.sh run CMD...   runs a command inside it
#   tools/practice-pc.sh open CMD...  opens a program inside it and leaves it running
#   tools/practice-pc.sh host         restarts only Homeport
#   tools/practice-pc.sh code         a fresh pairing code
#   tools/practice-pc.sh shot FILE    a picture of its screen
#   HOMEPORT_PRACTICE=two ...         a second practice PC beside the first
#
# Sealed: it has its own home folder, D-Bus, clipboard, sound server and process list. The owner's home folder,
# mouse, keyboard, speakers and microphone don't exist in there. It does share the network (phones have to reach
# it) and one graphics card for video. Files: ~/.cache/homeport/practice (home/ is its home folder).
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
N=${HOMEPORT_PRACTICE:-}                    # a name for a second practice PC beside the first (own build, own desktop)
D=$HOME/.cache/homeport/practice${N:+-$N}; H=$D/home; R=$D/run
UNIT=homeport-practice${N:+-$N}
BUILD=$HOME/.cache/homeport/build/practice${N:+-$N} # compile cache on the disk: /tmp is memory, and this grows to 8 GB
BIN=$D/bin
PKG=app.homeport.dev
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"

gpu() {   # the RX 9060 XT if there is one, so the big card stays with the AI
  local c
  for c in /sys/class/drm/renderD*; do [ "$(cat "$c/device/device" 2>/dev/null)" = 0x7590 ] && { echo "/dev/dri/${c##*/}"; return; }; done
  ls /dev/dri/renderD* | head -1
}

inside() {
  local cg p k=""
  cg=$(systemctl --user show -p ControlGroup --value $UNIT)
  [ -n "$cg" ] && for p in $(cat "/sys/fs/cgroup$cg/cgroup.procs" 2>/dev/null); do
    [ "$(cat "/proc/$p/comm" 2>/dev/null)" = kwin_wayland ] && { k=$p; break; }; done
  [ -n "$k" ] || { echo "The practice PC isn't running (tools/practice-pc.sh start)" >&2; return 3; }
  nsenter -t "$k" -U -m -i -u -p --preserve-credentials --wdns=/home/practice env -i HOME=/home/practice USER=practice \
    PATH=/usr/bin LANG=en_US.UTF-8 XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-hp \
    DBUS_SESSION_BUS_ADDRESS="$(cat "$H/.bus")" XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland KDE_FULL_SESSION=true \
    KDE_SESSION_VERSION=6 QT_QPA_PLATFORM=wayland XDG_DATA_DIRS=/usr/local/share:/usr/share XDG_CONFIG_DIRS=/etc/xdg "$@"
}

host() {
  local i n; touch "$H/log/homeport"
  inside pkill -x homeport 2>/dev/null; sleep 0.5; n=$(wc -l < "$H/log/homeport")
  setsid "$ROOT/tools/practice-pc.sh" run env RUST_LOG=homeport=debug NO_COLOR=1 HOMEPORT_NO_TRAY=1 /hp/homeport run >>"$H/log/homeport" 2>&1 </dev/null &
  # Only the log is looked at: a second Homeport program during the very first start can race it for the new key.
  for i in $(seq 60); do tail -n +$((n + 1)) "$H/log/homeport" | grep -q 'waiting for phones' && return 0; sleep 0.25; done
  echo "Homeport didn't start in the practice PC:"; tail -5 "$H/log/homeport"; return 1
}

case "${1:-}" in
build)
  mkdir -p "$BUILD/src" "$BIN"
  NDK=$(ls -d "$TC"/android-sdk/ndk/* | sort -V | tail -1)
  box() { distrobox enter homeport-build -- sh -c "export CARGO_TARGET_DIR='$BUILD/target' CARGO_BUILD_JOBS=12 ANDROID_NDK_HOME='$NDK' PATH=\$HOME/.cargo/bin:\$PATH; cd '$ROOT' && $1"; }
  box "cargo build --release -q -p homeport-host -p homeport-app -p homeport-im" || exit 1
  box "cargo build --release -q -p homeport-phone-core --example testclient" || exit 1
  install -m755 "$BUILD"/target/release/{homeport,homeport-app,homeport-im,examples/testclient} "$BIN/" || exit 1
  # The window (homeport-app) is linked to the build box's video libraries, which this PC has in another version or not at all.
  rm -rf "$BIN/lib"; mkdir -p "$BIN/lib"
  box "ldd '$BIN/homeport-app'" | awk '$2 == "=>" && $3 ~ /^\// && !/pulse/ {print $1, $3}' | while read -r n f; do [ -e "/usr/lib/$n" ] || echo "$f"; done > "$BUILD/libs"
  box "xargs -r -a '$BUILD/libs' cp -L -t '$BIN/lib'" || exit 1
  [ "${2:-}" = pc ] && { echo "Built the PC programs into $BIN"; exit 0; }
  rm -rf "$BUILD/src/android"; tar -C "$ROOT" --exclude=build --exclude=.gradle --exclude=jniLibs -cf - android | tar -C "$BUILD/src" -xf -
  J=$BUILD/src/android/app/src/main/jniLibs
  box "cargo ndk -t x86_64 -P 26 -o '$J' build --release -q -p homeport-phone-core" || exit 1
  find "$J" -name '*.so' ! -name 'libhomeport_phone_core.so' -delete
  ( cd "$BUILD/src/android" && echo "sdk.dir=$TC/android-sdk" > local.properties &&
    JAVA_HOME="$TC/jdk" ANDROID_HOME="$TC/android-sdk" ./gradlew :app:assembleDebug -PdevTwin -q --console=plain --max-workers=12 ) || exit 1
  APK=$BUILD/src/android/app/build/outputs/apk/debug/app-debug.apk
  # Only the side-by-side test copy may ever leave here: a plain debug build would replace the owner's app.
  "$(ls "$TC"/android-sdk/build-tools/*/aapt2 | sort -V | tail -1)" dump packagename "$APK" | grep -qx "$PKG" || { echo "The app isn't $PKG"; exit 1; }
  cp "$APK" "$BIN/homeport-test.apk"
  C=$BUILD/clip; mkdir -p "$C"; BT=$(ls -d "$TC"/android-sdk/build-tools/* | sort -V | tail -1); LIB=$(ls "$TC"/android-sdk/platforms/android-*/android.jar | sort -V | tail -1)
  "$TC/jdk/bin/javac" -nowarn --release 11 -cp "$LIB" -d "$C" tools/practice/Phone*.java 2>/dev/null &&
    JAVA_HOME="$TC/jdk" "$BT/d8" --lib "$LIB" --min-api 29 --output "$C" "$C"/Phone*.class && cp "$C/classes.dex" "$BIN/phone.dex" || { echo "The phone helpers didn't build"; exit 1; }
  echo "Built into $BIN" ;;
start)
  [ -x "$BIN/homeport" ] || { echo "Nothing built yet (tools/practice-pc.sh build)"; exit 1; }
  systemctl --user stop $UNIT 2>/dev/null
  rm -rf "$H" "$R"; mkdir -p "$H/.config/homeport" "$H/log" "$R"; chmod 700 "$R"
  printf '{"name":"Practice PC","accept_connections":true,"use_relays":true,"notifications":false,"max_kbps":40000,"auto_update":false}\n' > "$H/.config/homeport/settings.json"
  G=$(gpu)
  systemd-run --user --collect --unit=$UNIT -q \
    bwrap --unshare-pid --unshare-ipc --unshare-uts --hostname practice-pc --die-with-parent --new-session \
      --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib /lib64 --symlink usr/bin /sbin \
      --ro-bind /etc /etc --ro-bind /sys /sys --proc /proc --dev /dev --dev-bind "$G" "$G" \
      --tmpfs /tmp --tmpfs /run --tmpfs /var --ro-bind-try /run/systemd/resolve /run/systemd/resolve \
      --dir /run/user --bind "$R" /run/user/1000 --tmpfs /home --bind "$H" /home/practice --ro-bind "$BIN" /hp \
      --clearenv --setenv HOME /home/practice --setenv USER practice --setenv PATH /usr/bin \
      --setenv XDG_RUNTIME_DIR /run/user/1000 --setenv LANG en_US.UTF-8 \
      --ro-bind "$ROOT/tools/practice-pc.sh" /practice-pc.sh --chdir /home/practice \
      dbus-run-session -- bash /practice-pc.sh inside-the-box || exit 1
  for _ in $(seq 60); do [ -e "$H/.up" ] && break; sleep 0.5; done
  [ -e "$H/.up" ] || { echo "The practice desktop didn't come up (logs: $H/log)"; exit 1; }
  # KDE's "Allow remote control?" question, answered beforehand for this sealed desktop only.
  inside busctl --user call org.freedesktop.impl.portal.PermissionStore /org/freedesktop/impl/portal/PermissionStore \
    org.freedesktop.impl.portal.PermissionStore SetPermission sbssas kde-authorized true remote-desktop "" 1 yes >/dev/null || exit 1
  host || exit 1
  echo "The practice PC runs" ;;
inside-the-box)   # what the sealed box itself runs
  [ "$HOME" = /home/practice ] || { echo "Only for inside the box"; exit 2; }
  export XDG_CONFIG_DIRS=/etc/xdg XDG_DATA_DIRS=/usr/local/share:/usr/share XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland \
    XDG_SESSION_DESKTOP=KDE KDE_FULL_SESSION=true KDE_SESSION_VERSION=6 DESKTOP_SESSION=plasma QT_QPA_PLATFORM=wayland
  L=$HOME/log
  echo "$DBUS_SESSION_BUS_ADDRESS" > "$HOME/.bus"
  pipewire >"$L/pipewire" 2>&1 & sleep 0.5
  wireplumber >"$L/wireplumber" 2>&1 &
  pipewire-pulse >"$L/pulse" 2>&1 &
  # print() in window scripts goes to the log: the tests list the open windows that way
  QT_FORCE_STDERR_LOGGING=1 QT_LOGGING_RULES="*.debug=false;js.debug=true;kwin_scripting.debug=true" kwin_wayland --virtual --width 1920 --height 1080 --socket wayland-hp --no-lockscreen --xwayland >"$L/kwin" 2>&1 &
  for _ in $(seq 60); do [ -S "$XDG_RUNTIME_DIR/wayland-hp" ] && break; sleep 0.25; done
  export WAYLAND_DISPLAY=wayland-hp
  dbus-update-activation-environment --all >/dev/null 2>&1
  /usr/lib/kactivitymanagerd >"$L/activity" 2>&1 &
  /usr/lib/xdg-desktop-portal-kde >"$L/portal-kde" 2>&1 & sleep 1
  /usr/lib/xdg-desktop-portal >"$L/portal" 2>&1 &
  plasmashell >"$L/plasmashell" 2>&1 &
  for _ in $(seq 60); do busctl --user list | grep -q org.kde.klipper && break; sleep 0.25; done
  touch "$HOME/.up"; exec sleep infinity ;;
stop)  systemctl --user stop $UNIT 2>/dev/null; echo "The practice PC is off" ;;
run)   shift; inside "$@" ;;
open)  shift; inside true || exit 3; setsid "$ROOT/tools/practice-pc.sh" run "$@" >>"$H/log/programs" 2>&1 </dev/null & ;;
host)  host ;;
code)  inside timeout 8 /hp/homeport pair 2>&1 | grep -oE 'homeport1:[^ ]+' ;;
shot)  inside spectacle -b -n -f -o /home/practice/.shot.png >/dev/null 2>&1; for _ in 1 2 3 4 5 6; do [ -s "$H/.shot.png" ] && break; sleep 0.5; done; mv "$H/.shot.png" "$2" ;;
*)     sed -n '2,18p' "$0"; exit 2 ;;
esac
