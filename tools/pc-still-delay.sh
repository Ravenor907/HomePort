#!/usr/bin/env bash
# PC to PC: how late does a change on a still screen show? Runs the PC side's
# writer, compressor (libx264) and reader and the viewer's decoder, the real
# code, in one process on this PC. No screen, network or running Homeport is
# touched. Built and run inside the homeport-build box (the program links the
# box's ffmpeg libraries, and the box's ffmpeg compresses):
#   tools/pc-still-delay.sh         exit 0 if the worst of 5 changes is <= 150 ms
#   FIX=0 tools/pc-still-delay.sh   the same without the PC side's repeats
#   ENC=HEVC tools/pc-still-delay.sh  with the graphics card compressor (or ENC=H.264)
# Built into /tmp/homeport-pcstill-build (RAM); HOMEPORT_BUILD_DIR names another
# folder, J the number of threads.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=${HOMEPORT_BUILD_DIR:-/tmp/homeport-pcstill-build}
mkdir -p "$OUT"
distrobox enter homeport-build -- sh -c "cd '$PWD' && CARGO_TARGET_DIR='$OUT/target' \$HOME/.cargo/bin/cargo build --release -q -j${J:-12} -p homeport-host --example still_delay"
exec distrobox enter homeport-build -- env FIX="${FIX:-1}" ${ENC:+ENC="$ENC"} "$OUT/target/release/examples/still_delay"
