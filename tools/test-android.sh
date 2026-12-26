#!/usr/bin/env bash
# Runs the phone app's unit tests on this PC. No phone, emulator or Rust build needed.
set -euo pipefail
cd "$(dirname "$0")/../android"
TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"
export JAVA_HOME="$TC/jdk" ANDROID_HOME="$TC/android-sdk"
echo "sdk.dir=$ANDROID_HOME" > local.properties
./gradlew :app:testDebugUnitTest --console=plain "$@"
