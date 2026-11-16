#!/usr/bin/env bash
# Builds and publishes the release for the version in Cargo.toml, on this PC
# (about a minute; GitHub's Release workflow takes 15+ and is kept as a backup):
#   Homeport-<version>-PC.tar.gz  unpack, then double-click "Install Homeport"
#   Homeport-<version>.apk        the phone app, signed with the personal key
# Before running: set the version, write RELEASE_NOTES.md, commit and push to main.
# Run:  tools/release.sh
# If the release already exists, its files and notes are replaced.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=Ravenor907/HomePort
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"

v=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\)\.0"$/\1/p' Cargo.toml | head -n 1)
[ -n "$v" ] || { echo "No version found in Cargo.toml"; exit 1; }
grep -q "versionName = \"$v\"" android/app/build.gradle.kts \
  || { echo "android/app/build.gradle.kts doesn't say versionName = \"$v\""; exit 1; }

echo "== Checking that this is what's on GitHub's main"
git fetch -q origin main
[ "$(git rev-parse --abbrev-ref HEAD)" = main ] || { echo "Switch to main first"; exit 1; }
git diff --quiet HEAD || { echo "There are uncommitted changes; commit and push them first"; exit 1; }
sha=$(git rev-parse HEAD)
[ "$sha" = "$(git rev-parse origin/main)" ] || { echo "main and GitHub's main differ; push or pull first"; exit 1; }

echo "== Tests, then the PC programs (homeport-build container)"
distrobox enter homeport-build -- sh -c 'cd "'"$PWD"'" && ~/.cargo/bin/cargo test --workspace -q \
  && ~/.cargo/bin/cargo build --release -p homeport-host -p homeport-app'

echo "== The phone app"
tools/build-android.sh
apk=android/app/build/outputs/apk/release/app-release.apk
[ -f "$apk" ] || { echo "No signed phone app was built (is the signing key in ~/.config/homeport?)"; exit 1; }

echo "== Checking the app is signed with the personal key"
bt=$(ls -d "$TC"/android-sdk/build-tools/* | sort -V | tail -1)
got=$(PATH="$TC/jdk/bin:$PATH" JAVA_HOME="$TC/jdk" "$bt/apksigner" verify --print-certs "$apk" \
  | sed -n 's/.*certificate SHA-256 digest: //p' | head -n 1)
want=$("$TC/jdk/bin/keytool" -list -v -keystore "$HOME/.config/homeport/android-signing.keystore" \
  -storepass "$(cat "$HOME/.config/homeport/android-signing.pass")" \
  | sed -n 's/.*SHA256: //p' | head -n 1 | tr -d ':' | tr 'A-F' 'a-f')
[ -n "$got" ] && [ "$got" = "$want" ] || { echo "The app isn't signed with the personal key"; exit 1; }

echo "== Packing"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
pkg="$out/Homeport-$v"
mkdir -p "$pkg/icons"
cp target/release/homeport target/release/homeport-app packaging/install.sh \
  "packaging/Install Homeport.desktop" packaging/app.homeport.desktop \
  'packaging/app-homeport-app.homeport@.service' "$pkg/"
cp packaging/icons/*.svg "$pkg/icons/"
chmod +x "$pkg/homeport" "$pkg/homeport-app" "$pkg/install.sh" "$pkg/Install Homeport.desktop"
tar -C "$out" -czf "$out/Homeport-$v-PC.tar.gz" "Homeport-$v"
cp "$apk" "$out/Homeport-$v.apk"
files=("$out/Homeport-$v-PC.tar.gz" "$out/Homeport-$v.apk")

echo "== Publishing v$v"
if gh release view "v$v" --repo "$repo" >/dev/null 2>&1; then
  gh release upload "v$v" "${files[@]}" --repo "$repo" --clobber
  gh release edit "v$v" --repo "$repo" --notes-file RELEASE_NOTES.md
else
  gh release create "v$v" "${files[@]}" --repo "$repo" --target "$sha" \
    --title "Homeport $v" --notes-file RELEASE_NOTES.md
fi
echo "Done: https://github.com/$repo/releases/tag/v$v"
