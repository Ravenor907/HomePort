# Brief: 0.15, upright the picture fills the whole screen and the whole screen is the touchpad (phone side)

Written 2026-11-28 by the coordinator, before building. Not reviewed yet (it gets one review before the builder starts). One builder. Worktree `~/Projects/Homeport-wt/upright-full`, branch `feat/upright-full`, started from the tip of `test/emu-target` (the 0.14 code plus the emulator target for the break test). No other helper runs in this repo.

## 1. Outcome, in the owner's words
The owner, 2026-11-28, after trying 0.14 on the S25: "it works great", and: "when I'm in vertical mode on my phone, controlling the computer, I don't think I need a track pad at the bottom in a small screen on top. in the whole thing be a trackpad with a completely full screen even if it's vertical".

When this works, holding the phone upright looks and behaves like holding it sideways: the PC picture uses the whole phone screen and a finger anywhere on it works the pointer. Because the PC screen is wide and the phone is tall, the picture is enlarged until it fills the screen from top to bottom, and it slides along with the pointer so the pointer is always in view. Pinching out shows the whole PC screen as a band across the middle. The picture strip on top, the touchpad area under it and the folding controls bar between them are gone.

The coordinator's reading of "completely full screen" is "the picture covers the screen, no empty area" (taken as the recommended option; the owner then tries it on the S25).

## 2. Files
Read first: `android/app/src/main/java/app/homeport/SessionActivity.kt` (search `portrait`, `padGestures`, `fitVideo`, `following`, `applyCamera`, `typing`, `EdgeHandleAndPanel`, `ControlsCard`, `cardOpen`), `Gestures.kt`, `tools/break-test.sh` (every place that uses `UP`, `upright`, `card`, `px`/`py`, and `real_pc`), `docs/qa/regressions.md`, `docs/designs/briefs/layout-0.11.md` (the layout this piece replaces, item 2).

You own: `SessionActivity.kt`, `Store.kt` (only removing the setting that is no longer used), `MainActivity.kt` (help and guide text only), `tools/break-test.sh`, `tools/human-check.sh` (only what the new layout breaks), `docs/qa/regressions.md`, `RELEASE_NOTES.md`, and the version files (0.15: `Cargo.toml` 0.15.0 for every crate that carries the version, `Cargo.lock`, both `build.gradle.kts` versionCode 15 / "0.15", a metainfo release entry for 0.15 dated 2026-11-28).

Out of scope: the PC side (`crates/`), the protocol, the wake helper's code, sideways behaviour (it must stay exactly as it is), the picture quality setting, findings D to G in `HANDOFF.md`.

## 3. The behaviour to build
**Layout (upright becomes the sideways layout):**
- The picture's area is the whole screen in both orientations. The picture is laid out as sideways does it today (as large as fits, centred): upright that is the full width, in the middle of the screen.
- One touch surface: every touch goes to the one `gestures` object, in Trackpad or Touch mode as the switch says. Remove the second touchpad (`padGestures`, `padActive`) and everything that only served the strip layout: `videoBottomPx`, the box-height logic for upright (`boxH`, the upright branch of `applyBox`), the hint text "Touchpad: slide to move, tap to click, two fingers to scroll".
- Controls: upright uses the same edge handle ("Controls") and the same card beside it as sideways, with the same scrim and "Close". Remove the upright-only card under the picture, its fold-away bar, its 10 s timer, the "keep open" lock button and its saved setting (`cardOpen`, `cardLocked`, `cardTick`, `cardFingerDown`, `CARD_HIDE_MS`, `KeepOpenButton`, `Store.keepControlsOpen`). The card must fit an upright phone 1080 px wide at density 450 (384 dp) with all ten options reachable.
- Nothing that is no longer used stays in the code.

**The filled view (new, upright only):**
- "Filled" is the zoom at which the picture covers the screen from top to bottom: `fill = area height / laid-out picture height` (about 3.85 on a 1080 x 2340 screen with a 16:9 picture). The existing camera does the rest: `following` on, the picture centred on the pointer and clamped at the PC screen's edges (`applyCamera`, `clampT`).
- A session that goes live upright starts filled, centred on the PC's pointer when the PC has said where it is (`pcCursorKnown`), else on the middle. Rotating to upright does the same. Rotating to sideways shows the whole picture, as today. No jump or flash on the way in: the first picture the person sees upright is already filled, and a rotation settles without the picture hopping.
- Trackpad mode: the view follows the pointer at every zoom above the whole picture (as zoomed-in trackpad mode does today). Touch mode: taps land where the finger is, two fingers move the picture (as today when zoomed), and the session also starts filled.
- Pinch: the range upright is from 1 (the whole PC screen as a band across the middle) to `max(5, 2 x fill)`. Pinching out below about 1.01 lands on the whole picture as today (`resetZoom`). Sideways keeps 1 to 5.
- The "Fit" button: sideways as today. Upright it switches between the whole PC screen and filled (from anything else it goes to filled), with the existing 250 ms camera slide.
- Typing: unchanged rules (`enterTyping`, `typingZoom`, `retarget`, `exitTyping`), now with the whole screen as the area: the picture sits on the pointer in the room above the keys bar, and goes back to the view it had when the keyboard closes. The automatic keyboard rules from 0.14 stay as they are. A finger on the picture above the keys keeps working the pointer.
- Pointer speed: a slide of a given length moves the pointer the same distance on the PC as the same slide does sideways at the same zoom today (`updateSpeed` and `move` already divide by zoom; say in the report what a 300 px slide moves at filled zoom).
- Keep every existing dev-log line; add `DevLog.i("session", "upright view filled zoom=<x.xx>")` when the filled view is set, and the same with `whole` for the whole picture.

**Text:** the guide line in `MainActivity.kt` ("Hold the phone upright", now: the picture fills the screen and follows the pointer, slide anywhere to move it, pinch out to see the whole PC screen) and the first-run gesture help in the session (the handle on the right edge is now true upright too). Plain short words, no em dashes.

## 4. Done: checks, written before building
All device checks run on the emulator only: `TARGET=emu tools/break-test.sh` (the `homeport-s25` emulator, 1080 x 2340). Write the new checks U1 to U7 into the test-PC part of `tools/break-test.sh` FIRST and run it on the unchanged app: U1, U2 (lower slide), U3, U4 and U5 must FAIL there. Keep that output in your report. Then build. Do not loosen a check to get it green; if one seems wrong, stop and report. The test PC shows a test picture; look at one screenshot of it first so the picture checks fit what it really shows.
- **U1 "upright: the picture fills the screen":** right after connecting upright, take a screenshot. Expected: at 9 points (a 3 x 3 grid at 15 %, 50 % and 85 % of the width and height) the pixel belongs to the picture (not the empty background); the old layout fails at the lower points. Keep the screenshot as `upright-filled.png`.
- **U2 "upright: a slide anywhere moves the pointer, a tap anywhere clicks":** a one-finger slide of 200 px in the upper quarter and one in the lower quarter each make `PointerMove` or pointer position lines in the test PC's log; a tap at 80 % width, 85 % height makes exactly one `Button { code: 272` press and release. Nothing is typed.
- **U3 "upright: the view follows the pointer":** slide left until the pointer is at the PC screen's left edge, screenshot; slide right until it is at the right edge, screenshot. Expected: the two screenshots show different parts of the test picture (name the measurable difference you use, for example the mean colour of the middle column or a marker of the test picture), and the dev log's view lines show the picture's offset at its two limits.
- **U4 "upright: pinch out shows the whole PC screen":** pinch out (two-finger script or the existing debug zoom broadcast, see `registerDebugZoom`). Expected: screenshot `upright-whole.png` has the picture as a band 1080 px wide and about 607 px tall in the middle, empty above and below; dev log has the `whole` line. Then "Fit" brings back filled (U1's 9 points pass again).
- **U5 "upright: the controls are behind the handle":** "Controls" is on the screen; tapping it shows "End Session (hold)", all ten options and "Close"; "Close" hides them. The old bar under the picture is gone (no "Controls" node spanning the full width).
- **U6 "upright: the keyboard leaves the picture working":** open the keyboard from the controls. Expected: the keys bar ("Esc", "Tab") sits above the keyboard, the picture shows above it (3 points at 15 % height belong to the picture), a 150 px slide at 15 % height moves the pointer and types nothing (the "Typed:" strip stays empty), and after closing the keyboard the view is filled again.
- **U7 "rotation":** sideways to upright ends filled (U1's points), upright to sideways ends on the whole picture (as the existing sideways checks expect), the session stays connected (no new "connected" line, no crash record).
- **Must keep passing:** `tools/check.sh`; the whole `TARGET=emu tools/break-test.sh` upright and with `SIDEWAYS=1` (every line `ok` or one of the listed `not checked (emulator)` lines). Existing steps that describe the old upright layout (where they tap, how they open the controls, the 10 s fold) are changed to the new layout; list each one you changed and why. Their expected results stay.
- **The real-PC part (`real_pc`, N1 to N6 and the zoom checks):** change only where a finger goes (any spot on the screen now) so they still fit; their expected numbers stay. Do NOT run it: it takes over the owner's screen; the coordinator runs it and it must then pass unchanged.
- **Smooth motion:** during a 2 s slide in the filled view and during the Fit slide, read `dumpsys gfxinfo app.homeport.dev framestats` and report frames and janky frames. An emulator's numbers are not proof for the phone; the coordinator checks on the S25.
- Regression list: reword the rows that describe the strip layout (do not delete them), and add rows for U1 to U7 with source "2026-11-28, owner" and `[auto: TARGET=emu tools/break-test.sh]`. `RELEASE_NOTES.md` becomes the notes for 0.15 in the same plain style and keeps the 0.14 fixes in it (0.14 was never published).

## 5. Rules (you do not see the coordinator's memory)
- Build only through the project's scripts (`tools/check.sh`, `tools/break-test.sh`); they build in the `homeport-build` distrobox with output under `/tmp/` (RAM). At most 12 threads; the emulator gets 4 cores. Other work is running on this PC.
- No push. No writes under `~/.claude`. No `sudo`. No downloads. Do not restart the PC's Homeport service and do not install anything on the PC.
- Devices: the emulator `emulator-5586` only, always by serial. Never touch the S25, the tablet, the TV or the S8, and never stop an emulator or QEMU process you did not start.
- A run started in the background is stopped with `kill -HUP`, never left running; check with `pgrep -af break-test` that it is gone.
- On a failure: read the evidence first (`~/.cache/homeport/break-emu/`), fix one cause, run again. After 3 failed rounds on the same check, stop and report.
- Motion must be smooth: no jumps or flicker when the view is set, on rotation, on Fit or when the keyboard opens and closes.
- Commits: `git -c user.name=Ravenor907 -c user.email=Ravenor907@users.noreply.github.com commit`, no AI or co-author lines, no em dashes anywhere, versions with one dot, plain short words in everything a person reads.

## 6. Progress
After each step append `HH:MM <percent>% <plain words>` to `progress.log` at the top of the worktree (clock from `date +%H:%M`; not committed). No messages in between.

## 7. Stop and ask when
A protocol or PC-side change seems needed; a file outside your list is needed; a check in section 4 seems wrong; the emulator cannot show what a check needs; anything cannot be undone. To stop: write the question at the top of `REPORT.md` and end.

## 8. Results
Before stopping write `.agent-results.md` at the top of the worktree: `commit: <full hash>`, then one line per command run, `$ <command> -> exit <code>`. Write the report to `REPORT.md` at the top of the worktree (not committed), exactly: **Ran** (each command with its last lines, including the failing run before the change), **Device proof** (emulator, each of U1 to U7 with the measured numbers, screenshot paths, commit and build type), **Not verified** (including the real-PC part and the S25), **Changed beyond the brief**, **Commit(s)**.
