#!/usr/bin/env bash
# The full break test on the S8 (Claude's test phone): pairing, taps, touchpad, modes, panel,
# typing, PC drop and reconnect, end and reconnect, hold-to-wake. Records a pass for the
# release gate. Works upright or sideways. Same script as the S25 run: tools/s25-break.sh.
cd "$(dirname "$0")/.." && TARGET=s8 exec bash tools/s25-break.sh
