#!/usr/bin/env bash
# Puts a release on Homeport's update site, where installed apps look for new
# versions. The site is the public repository Ravenor907/HomePort-updates,
# which holds only the finished app files (never the source):
#   - its release v<version>: the three app files and latest.json, which the
#     phone app and the wake helper check;
#   - its GitHub Pages site (https://ravenor907.github.io/HomePort-updates/):
#     the signed Flatpak repository that installed PCs update from, deployed
#     by that repository's own workflow when the release appears.
#
#   tools/publish-updates.sh <version> <flatpak file> <phone apk> <helper apk>
#   tools/publish-updates.sh --local DIR <version> <flatpak file> <phone apk> <helper apk>
#       (builds the site into DIR only, for tests; nothing is published)
#
# Needs the update key in ~/.config/homeport/flatpak-gpg and the Flatpak just
# built in target/flatpak/repo (tools/build-flatpak.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
updates_repo=Ravenor907/HomePort-updates
site_url="https://ravenor907.github.io/HomePort-updates"
local_dir=""
if [ "${1:-}" = "--local" ]; then
  local_dir=$2
  shift 2
fi
v=$1 flatpak_file=$2 apk=$3 helper_apk=$4
[ -n "$local_dir" ] && site_url="${HOMEPORT_SITE_URL:-http://127.0.0.1:8737}"
gpg_home="$HOME/.config/homeport/flatpak-gpg"
key=$(gpg --homedir "$gpg_home" --list-keys --with-colons | awk -F: '/^fpr/{print $10; exit}')
[ -n "$key" ] || { echo "No update key in $gpg_home"; exit 1; }
ref=app/io.github.ravenor907.Homeport/x86_64/master

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
site=$work/site
mkdir -p "$site"

echo "== The Flatpak repository (only the newest version)"
ostree init --mode=archive-z2 --repo="$site/repo"
ostree pull-local --repo="$site/repo" --depth=0 target/flatpak/repo "$ref"
# Checked with only the public key, as installed PCs check it.
mkdir -m 700 "$work/verify"
cp packaging/flatpak/homeport-updates.gpg "$work/verify/trustedkeys.gpg"
ostree --repo="$site/repo" show "$ref" --gpg-homedir="$work/verify" | grep -q "Good signature" \
  || { echo "The Flatpak isn't signed with the update key"; exit 1; }
flatpak build-update-repo --gpg-sign="$key" --gpg-homedir="$gpg_home" --title="Homeport" \
  --default-branch=master "$site/repo" >/dev/null

gpgkey=$(base64 -w0 packaging/flatpak/homeport-updates.gpg)
cat > "$site/homeport.flatpakrepo" <<EOF
[Flatpak Repo]
Title=Homeport
Url=$site_url/repo/
Homepage=$site_url/
Comment=Updates for Homeport
GPGKey=$gpgkey
EOF
cat > "$site/homeport.flatpakref" <<EOF
[Flatpak Ref]
Title=Homeport
Name=io.github.ravenor907.Homeport
Branch=master
Url=$site_url/repo/
SuggestRemoteName=homeport
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
IsRuntime=false
GPGKey=$gpgkey
EOF

echo "== latest.json"
dl="https://github.com/$updates_repo/releases/download/v$v"
[ -n "$local_dir" ] && dl="$site_url"
sum() { sha256sum "$1" | cut -d' ' -f1; }
# The "New" list of the release notes, as plain text.
notes=$(python3 -c '
import re
text = open("RELEASE_NOTES.md", encoding="utf-8").read()
new = text.split("**New**", 1)[-1].split("\n**", 1)[0]
lines = [l for l in new.splitlines() if l.startswith("- ")]
print(re.sub(r"\*\*|`", "", "\n".join(lines))[:1500])
')
V="$v" NOTES="$notes" DL="$dl" \
  PHONE_SUM="$(sum "$apk")" HELPER_SUM="$(sum "$helper_apk")" FLATPAK_SUM="$(sum "$flatpak_file")" \
  python3 -c '
import json, os, sys
e = os.environ
v, dl = e["V"], e["DL"]
json.dump({
    "version": v,
    "notes": e["NOTES"],
    "phone": {"url": f"{dl}/Homeport-{v}.apk", "sha256": e["PHONE_SUM"]},
    "wake_helper": {"url": f"{dl}/Homeport-Wake-Helper-{v}.apk", "sha256": e["HELPER_SUM"]},
    "flatpak": {"url": f"{dl}/Homeport-{v}.flatpak", "sha256": e["FLATPAK_SUM"]},
}, open(sys.argv[1], "w"), indent=1)
' "$site/latest.json"

cat > "$site/index.html" <<EOF
<!doctype html><meta charset="utf-8"><title>Homeport updates</title>
<h1>Homeport updates</h1>
<p>Installed Homeport apps update themselves from here. Version $v.</p>
<ul><li><a href="homeport.flatpakref">Install Homeport on a PC</a> (Flatpak)</li><li><a href="latest.json">latest.json</a></li></ul>
EOF

if [ -n "$local_dir" ]; then
  mkdir -p "$local_dir"
  rm -rf "${local_dir:?}"/*
  cp -r "$site"/. "$local_dir"/
  cp "$apk" "$local_dir/Homeport-$v.apk"
  cp "$helper_apk" "$local_dir/Homeport-Wake-Helper-$v.apk"
  cp "$flatpak_file" "$local_dir/Homeport-$v.flatpak"
  echo "Site built in $local_dir"
  exit 0
fi

echo "== Publishing v$v to $updates_repo"
tar -czf "$work/update-site.tar.gz" -C "$site" .
files=("$work/update-site.tar.gz" "$site/latest.json")
cp "$flatpak_file" "$work/Homeport-$v.flatpak"; files+=("$work/Homeport-$v.flatpak")
cp "$apk" "$work/Homeport-$v.apk"; files+=("$work/Homeport-$v.apk")
cp "$helper_apk" "$work/Homeport-Wake-Helper-$v.apk"; files+=("$work/Homeport-Wake-Helper-$v.apk")
if gh release view "v$v" --repo "$updates_repo" >/dev/null 2>&1; then
  gh release upload "v$v" "${files[@]}" --repo "$updates_repo" --clobber
else
  gh release create "v$v" "${files[@]}" --repo "$updates_repo" --latest \
    --title "Homeport $v" --notes "Update files for Homeport $v. Installed apps pick them up by themselves."
fi
echo "== Waiting for the update site to go live"
before=$(gh run list --repo "$updates_repo" --workflow pages.yml --limit 1 --json databaseId --jq '.[0].databaseId // 0')
gh workflow run pages.yml --repo "$updates_repo" --ref main
run=$before
for i in $(seq 1 30); do
  sleep 4
  run=$(gh run list --repo "$updates_repo" --workflow pages.yml --limit 1 --json databaseId --jq '.[0].databaseId // 0')
  [ "$run" != "$before" ] && break
done
[ "$run" != "$before" ] || { echo "The site's workflow didn't start"; exit 1; }
gh run watch "$run" --repo "$updates_repo" --exit-status >/dev/null || { echo "Publishing the site failed: gh run view $run --repo $updates_repo --log-failed"; exit 1; }
for i in $(seq 1 30); do
  got=$(curl -fsSL "$site_url/latest.json" 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])' 2>/dev/null || true)
  [ "$got" = "$v" ] && break
  sleep 10
done
[ "$got" = "$v" ] || { echo "The update site doesn't show $v yet; check $site_url/latest.json"; exit 1; }
curl -fsSL "https://github.com/$updates_repo/releases/latest/download/latest.json" | grep -q "\"version\": \"$v\"" \
  || { echo "latest.json from the release doesn't say $v"; exit 1; }
echo "Update site: $site_url (version $v)"
