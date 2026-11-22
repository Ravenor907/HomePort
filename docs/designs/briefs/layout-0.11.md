# Brief: session layout (owner-approved mock-ups, 2026-11-22)

## Outcome (owner's words)
"No wasted space", "Portrait mode on HomePort would be great", and when typing "the keyboard layout doesn't show the text being edited". The owner approved the three mock-ups in `~/Downloads/homeport-mockups/mockups.html` (picture: `~/Desktop/HomePort mock-ups.png`). Build them to match.

## Files you own
- `android/app/src/main/java/app/homeport/SessionActivity.kt` (main work), `Gestures.kt`, `KeyInput.kt`, `PointerView.kt`, `Store.kt` (new prefs only)
- `android/app/src/main/AndroidManifest.xml` (only SessionActivity's `screenOrientation`)
- `android/app/src/main/java/app/homeport/MainActivity.kt` (help/guide text only: the GUIDE list and CLIP_FILES/TROUBLE strings)
- `docs/qa/regressions.md` (add rows for the new behaviour)
- Out of scope: `crates/**` (the PC side and phone core), the wake helper, pairing screens, protocol changes. Nobody else is building at the same time.

## What to build
1. **Sideways controls card (mock-up 1).** Replace the full-height `ControlPanel` with a card that wraps its content: rounded 14dp, `glass` background, about 12dp from the right edge, vertically centred near the handle, width just enough for 5 columns (cap about 420dp). Top row: the small red End Session button (keep text "End Session"), latency chip, ✕ (contentDescription "Close"). Then the ten options in 2 rows of 5, in this order: Keyboard, Trackpad/Touch, Copy (green), Paste (green), Send file / Shortcuts, Screen, Fit, Quality, Help. Keep every existing action, dropdown menu and DevLog line. Tapping outside the card (scrim) or ✕ closes it. Keep the handle (contentDescription "Controls"), its drag and saved position. If the card is taller than the screen allows, it scrolls (keep End Session visible).
2. **Portrait (mock-up 2).** Change SessionActivity to `fullSensor` (rotation follows the phone). In portrait: the PC picture at the top, full width, keeping its aspect ratio; directly under it the same 10-option card always shown (no handle, no ✕) with End Session and latency in its top row; the rest of the screen is a touchpad area: one finger slides move the cursor (relative, like Trackpad mode), tap = left click, two-finger tap = right click, two-finger slide = scroll, using the existing gesture code. Touches on the picture itself keep today's behaviour (Touch mode taps there, pinch zoom). Landscape stays as today plus item 1. Rotation must not drop the session or reset the decoder wrongly (the surface is already re-created on rotation, see `surfaceCreated`); the activity already handles config changes itself (`configChanges` includes orientation), so re-layout on `onConfigurationChanged`.
3. **Typing (mock-up 3).** When the keyboard is open (both orientations):
   - The picture moves and zooms (about 2x) so the PC cursor's position (the last click; the app tracks `cursorX/cursorY`) sits in the middle of the area left above the keys bar. Restore the previous zoom/position when the keyboard closes.
   - A blue strip directly above the keys bar shows "Typed: " plus the last about 40 characters the phone sent (from KeyInput's text/keys; Backspace removes the last character from the strip). It clears 8 s after the last key and when the keyboard closes. Never log or save this text.
4. **Help/guide text:** mention that the phone can be held upright (touchpad under the picture) and that the picture follows what you type.

## Done, as runnable checks
- `cd ~/Projects/Homeport && tools/check.sh` passes (clippy, Rust tests, PC build, Android debug build).
- Device: the S8 only (serial 988e97324833353158). Load the `test-devices` skill, run `s8 who` and `claude-station activity list` first (don't touch it if anyone holds or announced it), then `tools/device-check.sh` must print PASSED. It uses labels "Controls", "End Session", "Trackpad", "Close": keep them.
- Then on the S8, with the same test-PC approach the check uses (copy its setup; test picture, taps only logged), take screenshots into `~/.cache/homeport/layout-shots/`: (a) sideways with the card open, (b) upright with the touchpad, (c) sideways keyboard open after typing "hello", (d) upright keyboard open after typing "hello". Check in the test PC log that a tap in the upright touchpad area arrives as `Button { code: 272 ...}` and a slide as PointerMove.
- Smooth motion: opening/closing the card, rotating, and the keyboard pan must animate without jumps.

## Rules
- Never touch the S25, the tablet or the TV. S8 only, claimed (`s8 claim "layout 0.11 (builder)"`).
- Build output under `/tmp/homeport-build` as tools/check.sh does (or `~/.cache/homeport/...` if a hook blocks /tmp). At most 12 threads.
- No push, no release, no writes under `~/.claude`. Commit locally on main, author `Ravenor907 <Ravenor907@users.noreply.github.com>`, no Co-Authored-By, no AI mentions. Several small commits are fine.
- Don't delete or loosen tests; if one looks wrong, report it.
- Clean up: uninstall test apps from the S8, `s8 release`, stop any test PC process you started, delete your build/cache folders except the screenshots.
- Append progress lines `HH:MM <percent>% <plain words>` to `~/Projects/Homeport/docs/designs/briefs/layout-0.11.progress` (don't commit it).

## Stop and ask when
A protocol or PC-side change is needed, a file outside the list is needed, the S8 is busy, or anything irreversible.

## Report format
Ran (commands + last lines), Device proof (S8, what was seen, commit hash, screenshot paths), Not verified, Changed beyond the brief, Commit(s).
