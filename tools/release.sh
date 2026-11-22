#!/usr/bin/env bash
# Builds and publishes the release for the version in Cargo.toml, on this PC
# (about a minute; GitHub's Release workflow takes 15+ and is kept as a backup):
#   Homeport-<version>.flatpak    the PC app: double-click it and Discover installs it
#   Homeport-<version>.apk        the phone app, signed with the personal key
#   Homeport-Wake-Helper-<version>.apk  the wake helper for a TV at home, same key
# Then it puts the same files on the update site (tools/publish-updates.sh),
# from which installed PCs, phones and wake helpers update themselves.
# Before running: set the version, write RELEASE_NOTES.md, commit and push to main.
# Run:  tools/release.sh
# If the release already exists, its files and notes are replaced.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=Ravenor907/HomePort
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"

v=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\)\.0"$/\1/p' Cargo.toml | head -n 1)
[ -n "$v" ] || { echo "No version found in Cargo.toml"; exit 1; }
for g in android/app/build.gradle.kts android/wakehelper/build.gradle.kts; do
  grep -qE "versionName = .*\"$v\"" "$g" || { echo "$g doesn't say versionName = \"$v\""; exit 1; }
done
meta=packaging/flatpak/io.github.ravenor907.Homeport.metainfo.xml
grep -m1 '<release ' "$meta" | grep -q "version=\"$v\"" || { echo "$meta: the newest <release> isn't $v (PCs would show the old version)"; exit 1; }

[ -d "$HOME/.config/homeport/flatpak-gpg" ] || { echo "The update key (~/.config/homeport/flatpak-gpg) is missing: PCs couldn't update themselves from this release"; exit 1; }

echo "== Checking that this is what's on GitHub's main"
git fetch -q origin main
[ "$(git rev-parse --abbrev-ref HEAD)" = main ] || { echo "Switch to main first"; exit 1; }
git diff --quiet HEAD || { echo "There are uncommitted changes; commit and push them first"; exit 1; }
sha=$(git rev-parse HEAD)
[ "$sha" = "$(git rev-parse origin/main)" ] || { echo "main and GitHub's main differ; push or pull first"; exit 1; }
# The break test must have passed on the S8 AND on a newer Android (tablet or S25), on this commit or on
# an earlier one that differs only in notes and documents (the tested code is the same).
tested=""
for c in $(git rev-list -n 10 HEAD); do
  [ "$c" = "$sha" ] || [ -z "$(git diff --name-only "$c" HEAD | grep -vE '^(RELEASE_NOTES\.md|HANDOFF\.md|README\.md|docs/|tools/release\.sh$)')" ] || break
  rec="$HOME/.cache/homeport/checked/$c"
  if grep -q 'passed on s8' "$rec" 2>/dev/null && grep -qE 'passed on (tab|s25)' "$rec" 2>/dev/null; then tested=$c; break; fi
done
[ -n "$tested" ] || { echo "This code hasn't passed the break test on the S8 AND on a newer Android (tablet or S25): TARGET=s8 / TARGET=tab tools/break-test.sh"; exit 1; }
echo "Break test passed on $(git rev-parse --short "$tested") (S8 and a newer Android)"

echo "== Tests (homeport-build container)"
distrobox enter homeport-build -- sh -c 'cd "'"$PWD"'" && ~/.cargo/bin/cargo test --workspace -q'

echo "== The PC app (Flatpak)"
tools/build-flatpak.sh
flatpak_file="target/flatpak/Homeport-$v.flatpak"
[ -f "$flatpak_file" ] || { echo "No Flatpak was built"; exit 1; }

echo "== The phone app and the wake helper"
tools/build-android.sh
apk=android/app/build/outputs/apk/release/app-release.apk
helper_apk=android/wakehelper/build/outputs/apk/release/wakehelper-release.apk
for a in "$apk" "$helper_apk"; do
  [ -f "$a" ] || { echo "No signed $a was built (is the signing key in ~/.config/homeport?)"; exit 1; }
done

echo "== Checking the apps are signed with the personal key"
bt=$(ls -d "$TC"/android-sdk/build-tools/* | sort -V | tail -1)
keyinfo=$("$TC/jdk/bin/keytool" -list -v -keystore "$HOME/.config/homeport/android-signing.keystore" \
  -storepass "$(cat "$HOME/.config/homeport/android-signing.pass")")
want=$(sed -n 's/.*SHA256: //p' <<<"$keyinfo" | sed -n 1p | tr -d ':' | tr 'A-F' 'a-f')
for a in "$apk" "$helper_apk"; do
  # Read each tool's whole output before picking the line, so no pipe is cut short.
  signer=$(PATH="$TC/jdk/bin:$PATH" JAVA_HOME="$TC/jdk" "$bt/apksigner" verify --print-certs "$a")
  got=$(sed -n 's/.*certificate SHA-256 digest: //p' <<<"$signer" | sed -n 1p)
  [ -n "$got" ] && [ "$got" = "$want" ] || { echo "$a isn't signed with the personal key"; exit 1; }
done

echo "== Packing"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
cp "$flatpak_file" "$out/Homeport-$v.flatpak"
cp "$apk" "$out/Homeport-$v.apk"
cp "$helper_apk" "$out/Homeport-Wake-Helper-$v.apk"
files=("$out/Homeport-$v.flatpak" "$out/Homeport-$v.apk" "$out/Homeport-Wake-Helper-$v.apk")

echo "== Publishing v$v"
if gh release view "v$v" --repo "$repo" >/dev/null 2>&1; then
  gh release upload "v$v" "${files[@]}" --repo "$repo" --clobber
  gh release edit "v$v" --repo "$repo" --notes-file RELEASE_NOTES.md
else
  gh release create "v$v" "${files[@]}" --repo "$repo" --target "$sha" \
    --title "Homeport $v" --notes-file RELEASE_NOTES.md
fi
echo "Released: https://github.com/$repo/releases/tag/v$v"

echo "== The update site"
tools/publish-updates.sh "$v" "$flatpak_file" "$apk" "$helper_apk"
echo "Done."
