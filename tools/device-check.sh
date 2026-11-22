#!/usr/bin/env bash
# The break test on the S8, Claude's test phone (Android 9). The tablet (Android 14) runs the same
# test with TARGET=tab; both must pass on a commit before tools/release.sh publishes it.
cd "$(dirname "$0")/.." && TARGET=s8 exec bash tools/break-test.sh
