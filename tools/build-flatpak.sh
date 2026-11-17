#!/usr/bin/env bash
# Builds Homeport as a Flatpak and writes target/flatpak/Homeport-<version>.flatpak:
# one file that installs with a double-click (Discover opens).
#   tools/build-flatpak.sh            build the file
#   tools/build-flatpak.sh --install  build it and install it for this user
# Needs flatpak-builder (Flathub's org.flatpak.Builder works too). The crates are
# downloaded first (cargo vendor), so the build itself runs offline.
#
# Updates: with the update key (~/.config/homeport/flatpak-gpg) the build is
# signed, and the file remembers Homeport's update site, so an install keeps
# itself up to date (tools/publish-updates.sh puts new versions there).
# HOMEPORT_UPDATE_URL points it at another site (tests).
set -euo pipefail
cd "$(dirname "$0")/.."
update_url="${HOMEPORT_UPDATE_URL:-https://ravenor907.github.io/HomePort-updates/repo/}"
gpg_home="$HOME/.config/homeport/flatpak-gpg"
sign=() bundle_update=()
if [ -d "$gpg_home" ]; then
  key=$(gpg --homedir "$gpg_home" --list-keys --with-colons | awk -F: '/^fpr/{print $10; exit}')
  sign=(--gpg-sign="$key" --gpg-homedir="$gpg_home")
  bundle_update=(--repo-url="$update_url" --gpg-keys=packaging/flatpak/homeport-updates.gpg)
else
  echo "No update key: this build won't update itself."
fi
v=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\)\.0"$/\1/p' Cargo.toml | head -n 1)
[ -n "$v" ] || { echo "No version found in Cargo.toml"; exit 1; }
out=target/flatpak
src=$out/src

echo "== Preparing the sources"
rm -rf "$src"
mkdir -p "$src/.cargo"
cp -r Cargo.toml Cargo.lock crates packaging "$src/"
if command -v distrobox >/dev/null; then
  distrobox enter homeport-build -- sh -c "cd '$PWD/$src' && ~/.cargo/bin/cargo vendor --locked -q vendor >/dev/null"
else
  (cd "$src" && cargo vendor --locked -q vendor >/dev/null)
fi
cat > "$src/.cargo/config.toml" <<'TOML'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
TOML

echo "== Building the Flatpak"
if command -v flatpak-builder >/dev/null; then fb=(flatpak-builder); else fb=(flatpak run org.flatpak.Builder); fi
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
"${fb[@]}" --user --force-clean --install-deps-from=flathub --disable-rofiles-fuse \
  "${sign[@]}" --repo="$out/repo" "$out/build" packaging/flatpak/io.github.ravenor907.Homeport.yml
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo "${bundle_update[@]}" \
  "$out/repo" "$out/Homeport-$v.flatpak" io.github.ravenor907.Homeport
ls -l "$out/Homeport-$v.flatpak"

if [ "${1:-}" = "--install" ]; then
  flatpak install --user -y --reinstall "$out/Homeport-$v.flatpak"
fi
