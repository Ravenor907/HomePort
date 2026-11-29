# Brief: four fixes to the emulator target of the break test (same piece as emu-target)

Worktree `/home/deck/Projects/Homeport-wt/emu-target`, branch `test/emu-target`, starting commit 5ebea56 plus the commit that adds this brief. One builder, no other helper works in this worktree. Read `docs/designs/briefs/emu-target.md` first: its sections 5 (rules), 6 (progress), 7 (stop and ask) and 8 (results file and report) apply here unchanged.

## 1. Outcome in the owner's words
"When the break test runs on the emulator, a pass is a real pass: two runs cannot spoil each other, the test never stops an emulator that is not its own, the other checks cannot delete its files, and it always tests the phone shape the script describes."

## 2. Files
- Read and own: `tools/break-test.sh` (the emulator parts: the lines around `EMU_DIR`, `emu_start`, `emu_stop`, the "before touching the device" block, `cleanup` and `finish`).
- Read only: `tools/check.sh` (lines 25 to 29 show why finding 3 exists). Do not change it.
- Out of scope: the app, the PC programs, the checks themselves, the s8, tab and s25 targets (their behaviour must not change), anything under `/tmp/homeport-pcptr-build` and `/tmp/hp-*` (another piece of work uses them).

## 3. The four fixes (from the one review of 5ebea56)
1. **Two emu runs at once.** Today nothing stops a second `TARGET=emu` run, and its start empties the first run's `results.txt` (the `: > "$OUT"` line), so the first run can record a false pass; it also uninstalls the test copy under the first run. Fix: for `TARGET=emu` only, take an exclusive lock that fails at once (`flock -n`) before anything in `~/.cache/homeport/break-emu/` is removed or emptied; if it is held, print "Another emulator run is going; not starting" and exit 3 without touching any file or the emulator. The lock must end with the script: programs the script starts (the emulator, the test PC, listeners) must not inherit the lock's file descriptor.
2. **Clean-up can stop an emulator that is not its own.** `emu_stop` sends `emu kill` to `emulator-5586` whenever `emu_pid` is set, even if the script's own emulator process already ended and something else now sits on that port. Fix: send `emu kill` only while `kill -0 "$emu_pid"` succeeds; otherwise print one line ("The emulator already ended; nothing to stop") and only clean the script's own files. In the start loop, check that the script's own emulator process is alive before accepting "boot completed".
3. **`tools/check.sh` deletes the emulator's files.** It empties all of `/tmp/homeport-build` when it starts and when it ends. Fix (coordinator's choice): the emulator's folder becomes `/tmp/homeport-emu` (still RAM; it is not build output). `tools/check.sh` stays as it is.
4. **An old virtual device is reused unchecked.** Fix: write both `.ini` files before every start the script itself makes (not only when missing). For an emulator that already runs and that the script did not start: accept it only if `wm size` reports 1080x2340 and `wm density` reports 450; otherwise `finish "stopped: ..."` in plain words.

Keep the changes small and inside the emulator-only paths. No new options.

## 4. Done: checks, written before building
All runs on your final commit unless said otherwise. A background run is stopped with `kill -HUP`.
1. `bash -n tools/break-test.sh` exits 0, and `git diff --stat 5ebea56..HEAD` lists only `tools/break-test.sh` and this brief.
2. **Fails first (lock), on the starting commit, before you change anything:** start `TARGET=emu tools/break-test.sh` in the background; when `~/.cache/homeport/break-emu/results.txt` has at least one line, note its line count and start a second `TARGET=emu tools/break-test.sh`. Show that `results.txt` was emptied. Stop both with `kill -HUP`, check that nothing of yours is left (`pgrep -af 'qemu-system-x86_64|break-test'`, `adb devices`).
3. **Upright run 1, with a spoiled device file and the other checks running:** before it, cut `/tmp/homeport-emu/avd/homeport-s25.avd/config.ini` down to the single line `hw.lcd.density=999` (make the folders if missing). Start `TARGET=emu tools/break-test.sh`. Once the emulator is up, run `tools/check.sh` in the same worktree at the same time (12 threads). Expected: `tools/check.sh` passes; the emu run passes (every line `ok` or a listed `not checked (emulator)`, no `FAIL`, exit 0); `config.ini` holds `hw.lcd.width=1080`, `hw.lcd.height=2340`, `hw.lcd.density=450`; `adb -s emulator-5586 shell wm size` during the run says 1080x2340.
4. **Upright run 2, with a second run started against it:** when its `results.txt` has at least one line, note the line count and start a second `TARGET=emu tools/break-test.sh`. Expected: the second exits 3 within 5 s with the message from fix 1; `results.txt` has no fewer lines than before; the emulator still runs; the first run goes on and passes with exit 0. After it: `adb devices` no longer shows `emulator-5586`, `pgrep -af 'qemu-system-x86_64|break-test'` shows none of yours, the test copy `app.homeport.dev` is gone, and a third start is not refused by a left-over lock (checked by run 5 starting).
5. **Sideways:** `SIDEWAYS=1 TARGET=emu tools/break-test.sh` passes, same rule.
6. **Own emulator ended (fix 2):** start a run; when the emulator is up, `kill -9` the emulator process the script started (find it as the child of your run: it is yours; never any other QEMU). Expected: the run ends with a `FAIL` line and a non-zero exit, records no pass, prints the "already ended" line, and its output shows no `emu kill` was sent after that.
7. **Other targets unchanged (old check 8), only with a stand-in adb:** a Galaxy S8 is attached to adb now (serial ends 3158). Never send it a command and never let the script reach it. As in the first piece: with `HOME` pointing at a folder with a stand-in adb that shows no devices, `TARGET=s8 tools/break-test.sh` exits 3 with "The S8 isn't reachable over adb" and `TARGET=s25 tools/break-test.sh` without consent exits 2. If you are not sure the stand-in is safe, skip it and write "check 7: not verified".
8. `grep -n 'homeport-build' tools/break-test.sh` shows no emulator path.

Do not loosen or remove an existing check to get green. If a check here seems wrong, stop and report (section 7 of the first brief).

## 5. Rules added to section 5 of the first brief
- Other projects run `qemu-system-aarch64` machines on this PC, and the owner is using this PC's Homeport right now: never stop a process you did not start, never touch the Homeport service or its settings.
- At most 12 threads for builds, 4 cores for the emulator. Only one emu run of yours at a time, except the second start in checks 2 and 4.
- Commits as in the first brief (Ravenor907, no AI lines, no em dashes, plain short words).

## 6. Results
Progress lines go on in `progress.log` (start again from 0 %). Write `.agent-results.md` and `REPORT.md` anew, as section 8 of the first brief says; the report's **Device proof** lists checks 2 to 6 with their numbers.
