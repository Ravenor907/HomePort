#!/usr/bin/env bash
# Installs the Android build tools for Homeport into the home folder (no root).
# Safe to run again: steps that are already done are skipped.
set -euo pipefail

TC="${HOMEPORT_TOOLCHAIN:-$HOME/.local/share/homeport-toolchain}"
mkdir -p "$TC"
cd "$TC"

# Java (Temurin JDK 21)
if [ ! -x "$TC/jdk/bin/java" ]; then
  echo "== Downloading Java"
  curl -fsSL -o jdk.tar.gz "https://api.adoptium.net/v3/binary/latest/21/ga/linux/x64/jdk/hotspot/normal/eclipse"
  rm -rf jdk-tmp && mkdir jdk-tmp && tar -xzf jdk.tar.gz -C jdk-tmp
  rm -rf jdk && mv jdk-tmp/* jdk && rm -rf jdk-tmp jdk.tar.gz
fi
export JAVA_HOME="$TC/jdk"
export PATH="$JAVA_HOME/bin:$PATH"

# Android command-line tools
SDK="$TC/android-sdk"
if [ ! -x "$SDK/cmdline-tools/latest/bin/sdkmanager" ]; then
  echo "== Downloading Android command-line tools"
  zip=$(curl -fsSL https://dl.google.com/android/repository/repository2-3.xml \
        | grep -oE 'commandlinetools-linux-[0-9]+_latest\.zip' | sort -u | tail -1)
  curl -fsSL -o cmdline.zip "https://dl.google.com/android/repository/$zip"
  mkdir -p "$SDK/cmdline-tools"
  rm -rf "$SDK/cmdline-tools/latest" cmdline-tmp
  python3 -c "import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])" cmdline.zip cmdline-tmp
  mv cmdline-tmp/cmdline-tools "$SDK/cmdline-tools/latest"
  chmod +x "$SDK/cmdline-tools/latest/bin/"*
  rm -rf cmdline-tmp cmdline.zip
fi
SM="$SDK/cmdline-tools/latest/bin/sdkmanager"

echo "== Accepting licenses and installing SDK packages"
yes | "$SM" --sdk_root="$SDK" --licenses >/dev/null || true
# Pick the newest stable platform, build-tools and NDK the SDK offers.
list=$("$SM" --sdk_root="$SDK" --list 2>/dev/null)
platform=$(echo "$list" | grep -oE 'platforms;android-[0-9]+ ' | sort -t- -k2 -n | tail -1 | tr -d ' ')
build=$(echo "$list" | grep -oE 'build-tools;[0-9]+\.[0-9]+\.[0-9]+ ' | sort -V | tail -1 | tr -d ' ')
ndk=$(echo "$list" | grep -oE 'ndk;[0-9]+\.[0-9]+\.[0-9]+ ' | sort -V | tail -1 | tr -d ' ')
echo "   $platform  $build  $ndk"
"$SM" --sdk_root="$SDK" --install "platform-tools" "$platform" "$build" "$ndk" "cmdline-tools;latest" >/dev/null

# Gradle (used once to create the project's Gradle wrapper)
if [ ! -x "$TC/gradle/bin/gradle" ]; then
  echo "== Downloading Gradle"
  gv=$(curl -fsSL https://services.gradle.org/versions/current | python3 -c "import json,sys; print(json.load(sys.stdin)['version'])")
  curl -fsSL -o gradle.zip "https://services.gradle.org/distributions/gradle-$gv-bin.zip"
  rm -rf gradle-tmp && python3 -c "import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])" gradle.zip gradle-tmp
  rm -rf gradle && mv gradle-tmp/gradle-* gradle && rm -rf gradle-tmp gradle.zip
  chmod +x gradle/bin/gradle
fi

# Rust targets for the phone and the cargo-ndk helper
rustup target add aarch64-linux-android x86_64-linux-android >/dev/null
command -v cargo-ndk >/dev/null || cargo install cargo-ndk --locked >/dev/null

cat > "$TC/env.sh" <<EOF
export JAVA_HOME="$TC/jdk"
export ANDROID_HOME="$SDK"
export ANDROID_NDK_HOME="$SDK/$(echo "$ndk" | tr ';' '/')"
export PATH="$TC/jdk/bin:$TC/gradle/bin:$SDK/platform-tools:$SDK/cmdline-tools/latest/bin:\$PATH"
EOF
echo "== Done. Load with: source $TC/env.sh"
