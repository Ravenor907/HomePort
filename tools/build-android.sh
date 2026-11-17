#!/usr/bin/env bash
# Builds the Homeport Android apps: the phone app and the Wake Helper for TVs
# (release builds if a signing key exists, else debug).
set -euo pipefail
cd "$(dirname "$0")/.."
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"
NDK=$(ls -d "$TC"/android-sdk/ndk/* | sort -V | tail -1)

echo "== Building the phone core (Rust) for Android"
# CARGO_TARGET_DIR (if set) is passed on, so this can build beside another cargo build.
distrobox enter homeport-build -- sh -c "export ANDROID_NDK_HOME='$NDK' ${CARGO_TARGET_DIR:+CARGO_TARGET_DIR='$CARGO_TARGET_DIR'}; cd '$PWD' && \
  ~/.cargo/bin/cargo ndk -t arm64-v8a -t x86_64 -t armeabi-v7a -t x86 -P 26 -o android/app/src/main/jniLibs build --release -p homeport-phone-core"
find android/app/src/main/jniLibs -name '*.so' ! -name 'libhomeport_phone_core.so' -delete

echo "== Building the apps"
export JAVA_HOME="$TC/jdk" ANDROID_HOME="$TC/android-sdk"
cd android
echo "sdk.dir=$ANDROID_HOME" > local.properties
PASS_FILE="$HOME/.config/homeport/android-signing.pass"
if [ -f "$PASS_FILE" ]; then
  export HOMEPORT_KEYSTORE_PASSWORD="$(cat "$PASS_FILE")"
  ./gradlew assembleRelease -q --console=plain
else
  echo "No signing key yet: building a debug app only."
  ./gradlew assembleDebug -q --console=plain
fi
ls -1 app/build/outputs/apk/*/*.apk wakehelper/build/outputs/apk/*/*.apk
