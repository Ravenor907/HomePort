#!/usr/bin/env bash
# Builds Homeport for the PC from this checkout and installs it for this user.
# (Without building: download Homeport-<version>-PC.tar.gz from a release,
# unpack it and double-click "Install Homeport".)
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== Building (in the homeport-build container)"
distrobox enter homeport-build -- sh -c 'cd "'"$PWD"'" && ~/.cargo/bin/cargo build --release -p homeport-host -p homeport-app'

echo "== Installing"
HOMEPORT_BIN_DIR="$PWD/target/release" packaging/install.sh

echo
"$HOME/.local/bin/homeport" doctor || true
