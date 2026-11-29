# Upright full screen: review fixes (small piece after the review of 7efa78b)

## 1. Outcome
The real-PC part of the break test passes on a correct app as soon as the coordinator runs it (it was changed by reading only and never run), and four small app faults the review found are gone. Nothing the owner sees changes otherwise.

## 2. Files
- Worktree `~/Projects/Homeport-wt/upright-full`, branch `feat/upright-full`, from 7efa78b. Brief for the whole piece: `docs/designs/briefs/upright-full-screen.md` (its sections 4 to 8 still apply). The builder's `REPORT.md` there says what was built.
- You own: `tools/break-test.sh`, `android/app/src/main/java/app/homeport/SessionActivity.kt`, `docs/qa/regressions.md` (only if a row's wording must change). Nothing else.
- Out of scope: two-finger scroll upright (the owner decides; do not change it), `Gestures.kt`, anything on the PC side.
- Running at the same time: a builder on `feat/inapp-decode` (worktree `~/Projects/Homeport-wt/inapp-decode`, folder `/tmp/homeport-decode-build`, 8 threads, PC code only). Never touch either.

## 3. The fixes (from the review; line numbers at 7efa78b)
1. **(high, test only) `real_pc` waits for the controls to fold, and they no longer fold.** `tools/break-test.sh:289` and `:332` run `gonein "End Session (hold)" 30 || bad ...`. Upright there is no fold timer any more and the Trackpad/Touch switch does not close the card, so the wait times out, records a false failure, and at :289 the open card covers the screen so the later swipes never reach the picture. Close the card the way the first block of `real_pc` does (`closecard` or `tapon "Close"`), then check it is gone (`gonein "End Session (hold)" 5`, keep the `bad` line for when it really stays open).
2. **(low, test) `look()` reads the view after the screenshot.** `:292-295`: `shot`, then `wait $job`, then `view`, so `ty`/`bottom` come from later than the picture. Read `view` right before `shot`, while the slide is still running.
3. **(low, app) pinching out while typing upright puts part of the picture behind the keyboard.** `SessionActivity.kt:708-712`: `zoom <= 1.01` calls `resetZoom()` while `typing` is true; translation 0 centres the band in the full screen (rows about 866 to 1473) while the keys bar starts at about 1234. While typing, the smallest zoom and its place must keep the picture inside the room above the keys bar (as `typingZoom()` and the typing area already do).
4. **(low, app) the saved view goes stale when the picture size changes while typing.** `fitVideo` / `exitTyping`: a new `picW`/`picH` during typing (another PC screen chosen) keeps the old `savedCam` `tx`/`ty`, and `exitTyping` replays it unclamped. In `fitVideo`, when typing and the size changed, drop `savedCam` so the exit takes the "own view" path; any replayed `tx`/`ty` must be clamped.
5. **(low, app) the filled view can jump on the first PC pointer report.** `fillView` / `pcCursor`: if the PC's first Cursor event comes after the view went filled at the middle (`pcCursorKnown` false, `following` true, `lastLocalMove` 0), the view jumps there in one frame. Move to it smoothly (the same easing the view already uses when following), or hold the fill until the first Cursor event or a short timeout. The test PC never sends a position, so say in the report this is checked by reading and by a unit-level or debug-broadcast check only if one is cheap.

## 4. Done: checks
- Fix 1 and 2: by reading, plus a dry check that needs no real PC: run the two changed blocks' card-closing steps on the emulator against the test PC (for example a temporary local copy of the block, not committed) and show the card is gone and a swipe after it makes `test input` lines. Do NOT run `REAL_PC=1` (it takes over the owner's screen).
- Fix 3: on the emulator, upright, keyboard open, debug zoom below 1.01 (`DEBUG_ZOOM`): the view line's picture lower edge is at or above the keys bar top (within 2 px). Add it to U6 in `tools/break-test.sh` (this is a new check line, allowed). Show it fails on 7efa78b first.
- Fix 4: by reading, plus one line in the report on how it is clamped.
- Must keep passing: `TARGET=emu tools/break-test.sh` and `SIDEWAYS=1 TARGET=emu tools/break-test.sh` (every line ok or one of the four "not checked (emulator)" wake lines), then `tools/check.sh` (exit 0). Do not loosen any check.

## 5. Rules
- Start only when the unit `homeport-upright-verify` has ended (`systemctl --user is-active homeport-upright-verify` says inactive); it uses the same worktree and the emulator.
- Build only through the project's scripts (`tools/check.sh` empties `/tmp/homeport-build` when it starts and ends; the break test's own cache is `/tmp/homeport-break-build`). At most 12 threads.
- Emulator `emulator-5586` only, always by serial; one emulator run at a time. A Galaxy S8 may be attached to adb (serial ends 3158) and an unknown device HVA5WTTS may be listed: never send either any command. Never kill a QEMU you did not start.
- No push, no sudo, no downloads, no writes under `~/.claude`. Commits as Ravenor907 (`git -c user.name=Ravenor907 -c user.email=Ravenor907@users.noreply.github.com`), no AI or co-author lines. No em dashes in anything people read.
- Stop and ask (question at the top of `REPORT.md`, then end) if a fix needs a file outside the list or changes what the owner sees.

## 6. Progress
After each step append `HH:MM <percent>% <plain words>` to `progress.log` in the worktree.

## 7. Results
Overwrite `.agent-results.md` at the top of the worktree (`commit: <full hash>`, then `$ <command> -> exit <code>` per command), and write `REPORT.md` (keep the old one as `REPORT.first.md`) with: Ran, Device proof (emulator, commit, numbers), Not verified, Changed beyond the brief, Commit(s).
