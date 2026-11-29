#!/usr/bin/env bash
# PC to PC: how late does a change on a still screen show? Runs the PC side's
# writer, compressor (libx264) and reader and the viewer's decoder, the real
# code, in one process on this PC. No screen, network or running Homeport is
# touched. Run on the PC itself, outside the build box (it uses /usr/bin/ffmpeg):
#   tools/pc-still-delay.sh         exit 0 if the worst of 5 changes is <= 150 ms
#   FIX=0 tools/pc-still-delay.sh   the same with the fix switched off
#   ENC=HEVC tools/pc-still-delay.sh  with the graphics card compressor (or ENC=H.264)
# Built in the homeport-build box into /tmp/homeport-pcstill-build (RAM).
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=/tmp/homeport-pcstill-build
mkdir -p "$OUT"
distrobox enter homeport-build -- sh -c "cd '$PWD' && CARGO_TARGET_DIR='$OUT/target' \$HOME/.cargo/bin/cargo build --release -q -j12 -p homeport-host --example still_delay"
PATH=/usr/bin:$PATH exec "$OUT/target/release/examples/still_delay"
