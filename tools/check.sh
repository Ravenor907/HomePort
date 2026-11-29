#!/usr/bin/env bash
# One command for all of Homeport's checks. Run from the repo root: tools/check.sh
# Exit 0 only if everything passes. Builds run in the homeport-build box; all build
# output goes to /tmp/homeport-build (RAM; or HOMEPORT_BUILD_DIR), never into the repo. At most 12 threads.
#
# Runs (the same checks the Release workflow runs, minus packaging):
#   1. cargo clippy --workspace --all-targets -D warnings
#   2. cargo test --workspace
#   3. debug build of the PC programs (cargo build --workspace)
#   4. debug build of the phone core (cargo ndk, arm64-v8a + x86_64) and of both
#      Android apps (gradle assembleDebug), built from a copy under /tmp
# Skipped on purpose:
#   - cargo fmt --check: the code was never formatted with rustfmt (508 diffs); the
#     workflow does not run it either. Add it once the code is formatted.
#   - Flatpak package (tools/build-flatpak.sh): slow, release packaging only
#   - signed release APKs: need the signing key and its password
#   - Android lint: the workflow does not run it
#   - device tests (tools/break-test.sh on the S8, the tablet and the S25): need a device
set -euo pipefail
cd "$(dirname "$0")/.."
unset LISTEN_FDS LISTEN_PID LISTEN_FDNAMES LISTEN_PIDFDID
start=$SECONDS
J=12
ROOT=$PWD
OUT=${HOMEPORT_BUILD_DIR:-/tmp/homeport-build}
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"
NDK=$(ls -d "$TC"/android-sdk/ndk/* | sort -V | tail -1)
rm -rf "$OUT"; mkdir -p "$OUT"
trap 'rm -rf "$OUT"' EXIT

box() { distrobox enter homeport-build -- sh -c "export CARGO_TARGET_DIR='$OUT/target' CARGO_BUILD_JOBS=$J ANDROID_NDK_HOME='$NDK'; cd '$ROOT' && export PATH=\$HOME/.cargo/bin:\$PATH; $1" 2>&1 | sed -E '/^(Starting container|Installing basic|Setting up|Container Setup|[[:space:]]*$)/d'; return "${PIPESTATUS[0]}"; }

echo "== 1/4 clippy";  box "cargo clippy --workspace --all-targets -j$J -q -- -D warnings"
echo "== 2/4 tests";   box "cargo test --workspace -j$J -q"
echo "== 3/4 PC debug build"; box "cargo build --workspace -j$J -q"

echo "== 4/4 Android debug build"
mkdir -p "$OUT/src"
tar -C "$ROOT" --exclude=build --exclude=.gradle --exclude=jniLibs -cf - android | tar -C "$OUT/src" -xf -
# the phone core is built from the repo's sources into the copy's jniLibs
box "cargo ndk -t arm64-v8a -t x86_64 -P 26 -o '$OUT/src/android/app/src/main/jniLibs' build -q -p homeport-phone-core -j$J"
find "$OUT/src/android/app/src/main/jniLibs" -name '*.so' ! -name 'libhomeport_phone_core.so' -delete
export JAVA_HOME="$TC/jdk" ANDROID_HOME="$TC/android-sdk"
( cd "$OUT/src/android"
  echo "sdk.dir=$ANDROID_HOME" > local.properties
  ./gradlew assembleDebug -q --console=plain --max-workers=$J -Dorg.gradle.workers.max=$J )
ls "$OUT"/src/android/app/build/outputs/apk/debug/*.apk "$OUT"/src/android/wakehelper/build/outputs/apk/debug/*.apk >/dev/null

echo "All checks passed in $((SECONDS - start)) s."
