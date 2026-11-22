# Brief: zoom and pan stay inside the picture's area

## Outcome (owner's words, 2026-11-22)
"Zoom needs work." The owner's screenshot (upright, HomePort 0.10 on the S25): the PC picture is zoomed and drawn behind the controls card and the touchpad, all the way down the screen, instead of staying in its own area at the top.

## Files you own
- `android/app/src/main/java/app/homeport/SessionActivity.kt` (video placement, zoom, pan, the typing pan), `Gestures.kt` if needed.
- `docs/qa/regressions.md` (add a row).
- Out of scope: `crates/**`, MainActivity, the controls card's look. Nobody else is building at the same time.

## What to build
1. **The picture never leaves its area.** Upright: the area is the top box (full width, the picture's aspect ratio). Sideways: the whole screen. Clip the video to that area (the SurfaceView itself must not draw outside: put it in a container that clips, or size/position it so scaled content can't overflow; check that SurfaceView scaling with scaleX/scaleY actually clips; if not, use a matrix/viewport approach or a TextureView only if needed, and say which).
2. **Zoom and pan limits.** Zoom 1x to 5x. At any zoom, pan is clamped so the picture always covers its area (no empty bands, no sliding off). Pinch zooms around the fingers. "Fit" returns to 1x centred. Rotating the phone resets to Fit for the new area.
3. **Typing pan.** When the keyboard opens, the zoom-on-cursor (from the layout work) must also stay inside the visible area above the keys bar, and restore exactly on close.
4. **Touch mode mapping** stays correct at every zoom and pan (a tap lands on the PC where the finger is).

## Done, as runnable checks
- `cd ~/Projects/Homeport && tools/check.sh` passes.
- `tools/device-check.sh` passes on the S8 (check `s8 who` and `claude-station activity list` first). Before running it, the wake listener needs the PC firewall open: skip that part if you can't; say so. (The coordinator opens it.)
- On the S8 with a test PC (as `tools/s25-break.sh` sets one up), screenshots to `~/.cache/homeport/zoom-shots/`: upright at 1x, upright pinched to about 3x (use `adb shell input` two-finger is not possible: zoom with the app's own double-tap/pinch path via a small test hook only if one exists; otherwise call the zoom function from a debug-only intent extra, removed or guarded by BuildConfig.DEBUG), upright 3x after panning to a corner, upright with the keyboard open. In each, nothing of the PC picture appears below the picture area.
- In Touch mode at 3x, a tap's PointerTo in the test PC log matches the spot under the finger (state the numbers).

## Rules
- S8 only (never the S25, tablet or TV), claimed (`s8 claim "zoom fix (builder)"`).
- Build output as tools/check.sh does. At most 12 threads.
- No push, no release, no writes under `~/.claude`. Commit locally on main, author `Ravenor907 <Ravenor907@users.noreply.github.com>`, no Co-Authored-By, no AI mentions.
- Don't delete or loosen tests. Clean up the S8, stop test processes, delete build/cache folders except the screenshots. Don't leave untracked files in the repo (progress file goes to `~/.cache/homeport/zoom-fix.progress`).

## Stop and ask when
A PC-side or protocol change is needed, a file outside the list is needed, the S8 is busy, or anything irreversible.

## Report format
Ran (commands + last lines), Device proof (S8, numbers, commit hash, screenshot paths), Not verified, Changed beyond the brief, Commit(s).
