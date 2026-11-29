# Brief: PC to PC lag on a still screen (fix/pc-pointer)

## 1. Outcome (owner's words)
"It is totally unusable ... everything was way off when it came to using the cursor", "I'm noticing it more in the start menu", "still extremely slow, only PC to PC". From the phone it is "perfect".
When it works: controlling the Spare PC from this PC's Homeport window, a start-menu highlight follows the arrow as fast as it does from the phone.

## 2. What is known, and what you own
**Cause (measured 2026-11-28, see HANDOFF.md section "PC to PC pointer", items "CAUSE FOUND" and after):** the PC viewer draws its own pointer, so a moving mouse changes nothing in the picture, and the PC side then sends a picture only when the screen changes and repeats the last one once a second (`crates/host/src/capture.rs`, `spawn_writer`). Three places each hold the newest picture back until later ones arrive:
- the PC side's `AuSplitter` (`crates/host/src/video.rs`) cuts a picture only when the NEXT picture's start marker arrives (one picture held);
- the viewer's `ffmpeg` (`crates/viewer/src/video.rs`, fed through a pipe) holds two (measured with `~/.cache/homeport/pc-pointer/gap.py`: fed 0.5 s apart, each picture comes out 1000 ms late; an end marker after each picture halves that).
So on a still screen a change shows up to about 2 to 3 s late.

**The fix:**
1. **PC side, `spawn_writer` in `crates/host/src/capture.rs`:** when the screen goes still after a change, write the last picture again N more times at the normal picture spacing (`sh.interval`), then go back to the once-a-second repeat. Pick N from measurement so every hold above is pushed out (expect 3 or 4); say in the report which N and why.
2. **Viewer, `Decoder::feed` in `crates/viewer/src/video.rs`:** after each picture, write the codec's end marker (access unit delimiter) so ffmpeg knows the picture has ended. H.264: `00 00 00 01 09 f0`. HEVC: `00 00 00 01 46 01 50`. The PC side already puts a delimiter at the START of each picture (`h264_metadata=aud=insert`); do not send two in a row: strip a leading delimiter from the fed data when you append one after it, and test both codecs' byte handling.
3. **Viewer, `hardware_decoding()` in the same file:** this PC has two render cards (`renderD128` Intel, `renderD129` AMD, `LIBVA_DRIVER_NAME=radeonsi`); only the default one is tried, so it fails and decoding falls back to the processor. Try each `/dev/dri/renderD*` in order, remember the first that works, and pass it to the decoder with `-hwaccel_device <path>`. Log which card was chosen.

**Files you own:** `crates/host/src/capture.rs`, `crates/host/src/video.rs` (only if a test needs a hook), `crates/viewer/src/video.rs`, a new test tool `tools/pc-still-delay.sh` (plus any small helper it needs under `crates/*/examples/` or `tools/`), `tools/check.sh` (one change only: `OUT=${HOMEPORT_BUILD_DIR:-/tmp/homeport-build}`), `docs/qa/regressions.md` (one new row).
**Read first:** this brief, HANDOFF.md section "PC to PC pointer", the three files above, `crates/viewer/src/lib.rs` around the `feed` and `Decoder::start` calls, `~/.cache/homeport/pc-pointer/gap.py` (read only).
**Out of scope:** decoding inside the app with ffmpeg's libraries (bigger; needs the owner's word), the phone app, the Flatpak packaging, installing anything, the Wi-Fi warning idea.
**Running at the same time:** another builder on branch `test/emu-target` (worktree `~/Projects/Homeport-wt/emu-target`) runs `tools/check.sh` with the default `/tmp/homeport-build`. Never touch that folder or that worktree.

## 3. Done, as checks written before building
1. **Fail first (PC side):** a Rust unit test in `capture.rs` that puts one picture into the writer's slot after a still period and reads the writer's output: at least N copies of that picture must be written within `N * interval + 30 ms` of it. Commit the test alone first and show it failing on the old code (exit code and the failing line in the report), then the fix.
2. **Viewer bytes:** unit tests for the marker handling in `crates/viewer/src/video.rs` (pure byte functions: H.264 and HEVC, data with and without a leading delimiter, no doubled delimiter).
3. **End to end, `tools/pc-still-delay.sh`, run on this PC outside the build box (it uses `/usr/bin/ffmpeg`):** feeds the PC side's real encoder settings (`output_args` for libx264, the same `-bsf:v`) with raw pictures the way `spawn_writer` would, through the real `AuSplitter` and the real viewer `Decoder`, in one process: a still screen for 3 s, then one changed picture, then still again. It prints the time from the changed picture going in to the changed decoded picture coming out, for 5 changes, and the worst. Expected: on the old code (run it with the fix switched off, an environment switch is fine) the worst is 900 ms or more; with the fix the worst is **150 ms or less** at 60 pictures a second. Build into `/tmp/homeport-pcstill-build` only.
4. `HOMEPORT_BUILD_DIR=/tmp/homeport-pcstill-build tools/check.sh` passes (exit 0).
5. Hardware decoding: a one-line command in the report that shows which card was chosen on this PC (for example a small example program or a test marked `#[ignore]` run by hand). Expected: `/dev/dri/renderD129`.
6. Regression row: add one row to `docs/qa/regressions.md` for this fault ("PC to PC: a change on a still screen shows late"), with check 3 as its command. The owner found this fault first.

No real-device step for you: the coordinator measures on the Spare PC and asks the owner before installing (it restarts Homeport on both PCs).

## 4. Rules
- Tests define correctness. Never delete, skip or loosen a test to get green; if a test seems wrong, report it. Do not edit the checks in section 3 during a fix.
- Build output only in `/tmp/homeport-pcstill-build/`; never in the repo or `/tmp/homeport-build`. At most 12 threads (`-j12`).
- No push, no merge, no writes under `~/.claude`. Do not touch the owner's running Homeport (its service, its window, its settings, the Flatpak), the Spare PC, any phone or adb device, or other projects' qemu machines.
- Commits on branch `fix/pc-pointer` in worktree `~/Projects/Homeport-wt/pc-pointer`, as `Ravenor907 <Ravenor907@users.noreply.github.com>`, no AI or co-author lines. Plain short words, no em dashes.

## 5. Progress
After each step append `HH:MM <percent>% <plain words>` to `progress.log` at the top of the worktree (read the clock with `date +%H:%M`). Do not commit `progress.log`.

## 6. Stop and ask (write the question at the top of REPORT.md and stop) when
the fix needs a change to the network protocol, a file outside section 2 is needed, the end-to-end check cannot reach 150 ms with this design, or anything is irreversible.

## 7. Results and report
Before stopping write `.agent-results.md` at the top of the worktree: `commit: <full hash>`, then one line per command run, `$ <command> -> exit <code>`. Then `REPORT.md` with exactly: **Ran** (each command and the last lines of its output), **Device proof** (none expected; say so), **Not verified**, **Changed beyond the brief**, **Commit(s)**. Do not commit either file.
