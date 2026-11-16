#!/usr/bin/env bash
# Builds Homeport for the PC and installs it for this user (no root needed).
# Everything goes into the home folder, so SteamOS updates leave it alone.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== Building (in the homeport-build container)"
distrobox enter homeport-build -- sh -c 'cd "'"$PWD"'" && ~/.cargo/bin/cargo build --release -p homeport-host -p homeport-app'

echo "== Installing"
install -Dm755 target/release/homeport "$HOME/.local/bin/homeport"
install -Dm755 target/release/homeport-app "$HOME/.local/bin/homeport-app"
for icon in packaging/icons/*.svg; do
  install -Dm644 "$icon" "$HOME/.local/share/icons/hicolor/scalable/apps/$(basename "$icon")"
done
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
install -Dm644 packaging/app.homeport.desktop "$HOME/.local/share/applications/app.homeport.desktop"
# The old unit name clashed with the name Plasma gives apps it launches from the menu.
systemctl --user disable --now 'app-app.homeport@autostart.service' 2>/dev/null || true
rm -f "$HOME/.config/systemd/user/app-app.homeport@.service"
install -Dm644 'packaging/app-homeport-app.homeport@.service' "$HOME/.config/systemd/user/app-homeport-app.homeport@.service"
systemctl --user daemon-reload
systemctl --user enable 'app-homeport-app.homeport@autostart.service'
systemctl --user restart 'app-homeport-app.homeport@autostart.service'

echo
"$HOME/.local/bin/homeport" doctor || true
echo
echo "Homeport is running and will start at every login."
echo "Open \"Homeport\" from the app menu (or click its tray icon) to pair your phone."
