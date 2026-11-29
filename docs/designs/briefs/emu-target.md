# Brief: the break test on an emulator shaped like the S25 (tools only)

Written 2026-11-28 by the coordinator, before building. One builder. Worktree `~/Projects/Homeport-wt/emu-target`, branch `test/emu-target` (starts at the 0.14 code, commit 1400f2a). No other helper runs in this repo.

## 1. Outcome, in the owner's words
The owner (2026-11-26): "I truly only care about s25 and desktop right now, not s8", "S8 is just hardware, simulate from within". Phones are now simulated on this PC's Android emulators at the S25's size, then one short check on the S25 by the coordinator. Today `tools/break-test.sh` only knows real devices (S8, tablet, S25); the S8 is no longer attached and the tablet is not available. When this piece works, `TARGET=emu tools/break-test.sh` runs the whole break test on an emulator on this PC with no real phone, and prints the same result lines.

## 2. Files
Read first: `tools/break-test.sh` (all of it), `tools/helper-fgs-check.sh` (its header shows how this project starts an emulator), `HANDOFF.md` section 3. Nothing else unless a grep proves it is needed.

You own: `tools/break-test.sh`, `tools/device-check.sh` (only if its one line must change), `HANDOFF.md` section 3 (the one line that lists the targets). 

Out of scope: every file under `android/` and `crates/` (the app and the PC side do not change in this piece; if the app cannot work on an emulator without a change, stop and report), `tools/release.sh` and its gate (the coordinator decides that with the owner), the real-PC part's checks N1 to N6 (keep them exactly as they are).

## 3. What to build
- **A new target `emu`** in `tools/break-test.sh`, next to `s8`, `tab` and `s25`. The other three targets must behave exactly as before.
- **The emulator:** an AVD named `homeport-s25`: Android 14 (API 34), x86_64, 1080 x 2340 at density 450, no hardware keyboard (so the on-screen keyboard shows), 4 cores, 4 GB. Use what is already on this PC and download nothing: the emulator program is at `~/.local/share/homeport-toolchain/android-sdk/emulator/emulator`, an API 34 `google_apis` image is in `~/ci/android-sdk/system-images/android-34/google_apis` (read-only for you: point at it, do not change that folder; an API 35 image is in the toolchain folder if 34 cannot be used, say so in the report). The script creates the AVD when it is missing (so the piece works on a rebuilt PC), starts it headless on a fixed port (5586, serial `emulator-5586`) when it is not running, waits for boot, and stops it at the end only if the script started it. Start it the way `tools/helper-fgs-check.sh` describes (`-no-window -no-audio -no-boot-anim -no-snapshot -read-only`), with its temporary files under `/tmp/homeport-build/emu/` (in RAM), nothing new written to the SSD on each run.
- **The app for the emulator:** the script builds the phone core for `arm64-v8a` only. For `emu` build it for `x86_64` (the Rust target `x86_64-linux-android` is installed; never run `rustup`). Keep the "one core library only" clean-up working for both.
- **Connecting:** the emulator sits behind its own small network (the PC is 10.0.2.2 from inside; broadcasts do not leave it). The test pairs by typing the test PC's code, as now. Find out whether the test copy then connects to the test PC from the emulator. If it does not, read `host.log` and the app's dev log, try `adb reverse`/`adb forward` or the emulator's own port options, and if it still needs an app or PC-side change, stop and report what you tried.
- **What an emulator cannot do:** the wake step listens for wake signals from the phone's own address on UDP 7 and 9 (needs ports this session cannot open, and broadcasts do not leave the emulator). For `emu` only, print that step as `Wake signal: not checked (emulator)` in the results, never as ok, and do not require the UDP listener or the firewall check. Do the same for any other step that truly cannot run on an emulator, each with its reason; there must be no silent skips. Everything else runs.
- **Sideways:** `SIDEWAYS=1 TARGET=emu` turns the emulator sideways and puts it back, like the S8.
- **The real-PC part:** allow `REAL_PC=1 TARGET=emu` and `ONLY=real` (today only `s8` is allowed). Do NOT run it: it takes over the owner's screen and needs their yes; the coordinator runs it. Make sure by reading the code that nothing in `real_pc()` depends on the S8 (serial, `s8` tool, screen size in pixels); fix what does and list it in the report as "changed, not run".
- **Claims:** an emulator has no `s8`/`tab` claim. Leave `TOOL` empty for it. If `claude-station activity list` works, the script announces the run with `--needs cpu` as it does for devices and stops the notice at the end.
- **The pass record:** a full pass writes `break test passed on emu` to the same `~/.cache/homeport/checked/<commit>` file as the other targets.
- Update the header comment of the script and the targets line in `HANDOFF.md` section 3.

## 4. Done: checks, written before building
1. `bash -n tools/break-test.sh` exits 0.
2. `TARGET=emu tools/break-test.sh` on your final commit, upright: every result line is `ok` or one of the listed `not checked (emulator)` lines; no `FAIL`; exit code 0. Run it twice in a row; both must pass (the second run shows it cleans up after itself). After each run: `adb devices` no longer shows `emulator-5586`, `pgrep -af 'qemu-system|break-test'` shows none of yours, and the test copy `app.homeport.dev` is gone.
3. `SIDEWAYS=1 TARGET=emu tools/break-test.sh` once: same rule.
4. Same checks as a real phone: every check name in the last S8 run, `~/.cache/homeport/break-s8/results.txt` (read it before you start and keep a copy as `s8-results-before.txt` in the worktree, not committed), appears in `~/.cache/homeport/break-emu/results.txt` as `ok` or `not checked (emulator)`. List any name that is missing.
5. It really tests: break the test copy on purpose once without committing it (for example change the text "End Session" in a scratch copy of the app sources the script builds from, or stop the test PC mid-run) and show that the run then prints `FAIL` and exits non-zero. Put things back and say exactly what you did.
6. Look at the kept screenshots under `~/.cache/homeport/break-emu/` (at least one upright, one sideways) and say in one line each what they show: the app at 1080 x 2340 with the PC picture, not a black or frozen screen.
7. `tools/check.sh` passes on the final commit.
8. The other targets are untouched in behaviour: `TARGET=s8 tools/break-test.sh` still stops with "The S8 isn't reachable over adb" (exit 3) when no S8 is attached, and `TARGET=s25 tools/break-test.sh` without consent still exits 2. Never run the S25 or tablet targets beyond that.

Do not loosen or remove an existing check to get green. If one cannot pass on an emulator and is not a "truly cannot run" case, stop and report.

## 5. Rules (you do not see the coordinator's memory)
- Build only through the project's scripts; they build in the `homeport-build` distrobox with output under `/tmp/` (RAM). At most 12 threads for builds; the emulator gets 4 cores. Other work is running on this PC: never use more.
- No push. No writes under `~/.claude`. No `sudo`. No downloads of SDK parts or system images. Do not restart the PC's Homeport service, do not install anything on the PC, do not touch the real Homeport settings in `~/.var/app/io.github.ravenor907.Homeport/`.
- Devices: the emulator `emulator-5586` only, always by serial (`adb -s emulator-5586`). `adb devices` also shows the owner's S25, the TV and other devices: never send them a command. Never touch the tablet, the TV, the S8 or the S25. Another project may run its own emulators and QEMU machines: never stop a process you did not start.
- No sound: start the emulator with `-no-audio`.
- A run started in the background is stopped with `kill -HUP`, never left running. After stopping one, check with `pgrep -af break-test` that it is gone.
- On a failure: read the evidence first (`~/.cache/homeport/break-emu/`: failure.png, app-devlog.txt, host.log), fix one cause, run again. After 3 failed rounds on the same step, stop and report.
- Commits: `git -c user.name=Ravenor907 -c user.email=Ravenor907@users.noreply.github.com commit`, no AI or co-author lines, no em dashes anywhere (messages, comments, output text), plain short words in everything a person reads.

## 6. Progress
After each step append `HH:MM <percent>% <plain words>` to `progress.log` at the top of the worktree (read the clock with `date +%H:%M`; do not commit the file). No messages in between.

## 7. Stop and ask when
An app or PC-side change seems needed; a file outside your list is needed; a download seems needed; the emulator cannot show the picture (decoder) or cannot reach the test PC after the tries above; a check in section 4 seems wrong; anything cannot be undone. To stop: write the question at the top of `REPORT.md` and end.

## 8. Results
Before stopping write `.agent-results.md` at the top of the worktree: `commit: <full hash>`, then one line per command run, `$ <command> -> exit <code>`. Write the report to `REPORT.md` at the top of the worktree (not committed), exactly: **Ran** (each command with its last lines, including the on-purpose failing run), **Device proof** (emulator image and size, the two upright runs and the sideways run with their result lines, commit and build type), **Not verified** (said plainly, including the real-PC part), **Changed beyond the brief**, **Commit(s)**.
