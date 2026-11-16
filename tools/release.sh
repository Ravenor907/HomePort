#!/usr/bin/env bash
# Builds everything and publishes the release for the version in Cargo.toml:
#   Homeport-<version>-PC.tar.gz  unpack, then double-click "Install Homeport"
#   Homeport-<version>.apk        the phone app, signed with the personal key
# Run on the PC:  tools/release.sh "What changed, in plain words."
# If the release already exists, its files are replaced and the notes kept.
set -euo pipefail
cd "$(dirname "$0")/.."
notes="${1:?Say what changed: tools/release.sh \"What changed, in plain words.\"}"
v=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\)\.0"$/\1/p' Cargo.toml | head -n 1)
[ -n "$v" ] || { echo "No version found in Cargo.toml"; exit 1; }
repo=Ravenor907/HomePort

echo "== Building the PC programs"
distrobox enter homeport-build -- sh -c 'cd "'"$PWD"'" && ~/.cargo/bin/cargo build --release -p homeport-host -p homeport-app'

echo "== Building the phone app"
tools/build-android.sh
apk=android/app/build/outputs/apk/release/app-release.apk
[ -f "$apk" ] || { echo "No signed phone app was built (is the signing key in ~/.config/homeport?)"; exit 1; }

echo "== Packing"
out=$(mktemp -d)
pkg="$out/Homeport-$v"
mkdir -p "$pkg/icons"
cp target/release/homeport target/release/homeport-app packaging/install.sh \
  "packaging/Install Homeport.desktop" packaging/app.homeport.desktop \
  'packaging/app-homeport-app.homeport@.service' "$pkg/"
cp packaging/icons/*.svg "$pkg/icons/"
chmod +x "$pkg/homeport" "$pkg/homeport-app" "$pkg/install.sh" "$pkg/Install Homeport.desktop"
tar -C "$out" -czf "$out/Homeport-$v-PC.tar.gz" "Homeport-$v"
cp "$apk" "$out/Homeport-$v.apk"

echo "== Publishing v$v"
if gh release view "v$v" --repo "$repo" >/dev/null 2>&1; then
  gh release upload "v$v" "$out/Homeport-$v-PC.tar.gz" "$out/Homeport-$v.apk" --repo "$repo" --clobber
else
  gh release create "v$v" "$out/Homeport-$v-PC.tar.gz" "$out/Homeport-$v.apk" \
    --repo "$repo" --target main --title "Homeport $v" --notes "$notes"
fi
rm -rf "$out"
echo "Done: https://github.com/$repo/releases/tag/v$v"
