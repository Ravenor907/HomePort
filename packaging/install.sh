#!/usr/bin/env bash
# Installs or updates Homeport for this user from the files next to this
# script. Nothing to build, no root needed: everything goes into the home
# folder, so SteamOS updates leave it alone. Run it again to update.
# (HOMEPORT_BIN_DIR points at freshly built programs when installing from source.)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
bins="${HOMEPORT_BIN_DIR:-$here}"
unit='app-homeport-app.homeport@.service'

# Shows a message in a window when there is no terminal (double-clicked).
tell() {
  echo "$2"
  if [ ! -t 1 ]; then
    if command -v kdialog >/dev/null; then
      kdialog --title "Homeport" "--$1" "$2" 2>/dev/null || true
    else
      notify-send --app-name=Homeport Homeport "$2" 2>/dev/null || true
    fi
  fi
}
trap 'tell error "Homeport couldn'"'"'t be installed. It stopped at: $BASH_COMMAND"' ERR

install -Dm755 "$bins/homeport" "$HOME/.local/bin/homeport"
install -Dm755 "$bins/homeport-app" "$HOME/.local/bin/homeport-app"
for icon in "$here"/icons/*.svg; do
  install -Dm644 "$icon" "$HOME/.local/share/icons/hicolor/scalable/apps/$(basename "$icon")"
done
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
install -Dm644 "$here/app.homeport.desktop" "$HOME/.local/share/applications/app.homeport.desktop"
# The old unit name clashed with the name Plasma gives apps it launches from the menu.
systemctl --user disable --now 'app-app.homeport@autostart.service' 2>/dev/null || true
rm -f "$HOME/.config/systemd/user/app-app.homeport@.service"
install -Dm644 "$here/$unit" "$HOME/.config/systemd/user/$unit"
systemctl --user daemon-reload
systemctl --user enable 'app-homeport-app.homeport@autostart.service'
systemctl --user restart 'app-homeport-app.homeport@autostart.service'
trap - ERR

# Open the window so the next step (pairing) is right there.
pkill -x homeport-app 2>/dev/null || true
setsid "$HOME/.local/bin/homeport-app" >/dev/null 2>&1 < /dev/null &
tell msgbox "Homeport is installed and starts at every login.

Open Homeport from the app menu or its tray icon to pair your phone."
