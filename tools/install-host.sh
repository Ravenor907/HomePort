#!/usr/bin/env bash
# Builds Homeport for the PC and installs it for this user (no root needed).
# Everything goes into the home folder, so SteamOS updates leave it alone.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== Building (in the homeport-build container)"
distrobox enter homeport-build -- sh -c 'cd "'"$PWD"'" && ~/.cargo/bin/cargo build --release -p homeport-host'

echo "== Installing"
install -Dm755 target/release/homeport "$HOME/.local/bin/homeport"
install -Dm644 packaging/app.homeport.desktop "$HOME/.local/share/applications/app.homeport.desktop"
install -Dm644 'packaging/app-app.homeport@.service' "$HOME/.config/systemd/user/app-app.homeport@.service"
systemctl --user daemon-reload
systemctl --user enable --now 'app-app.homeport@autostart.service'

echo
"$HOME/.local/bin/homeport" doctor || true
echo
echo "Homeport is running and will start at every login."
echo "Pair your phone with:  ~/.local/bin/homeport pair"
