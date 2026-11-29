# Brief: in-app decoding, review fixes (coordinator, 2026-11-29 00:26)

## 1. Outcome (owner's words)
"PC to PC ... still very laggy compared to the phone to PC" (2026-11-28 22:37). The in-app decoder (commits up to 6e0fd7b) fixes the lag; this round makes it safe at the PC's real screen size before it is installed on both PCs.

## 2. Files you own, and what is out of scope
- Own: `crates/viewer/src/video.rs`, `crates/viewer/src/decode.c`, `crates/viewer/tests/data/` (new test files and README), this brief (commit it first as `docs/designs/briefs/inapp-fixes.md`).
- Read: `docs/designs/briefs/inapp-decode.md` (the piece's brief), the earlier `REPORT.md`.
- Out of scope: the PC side (`crates/host`), the app window (`crates/app`), the protocol, the Flatpak manifest. Stop and ask if one of them must change.
- Running at the same time: a builder in `~/Projects/Homeport-wt/upright-full` with the emulator. Never touch it, `/tmp/homeport-build`, adb or any emulator.

## 3. Fixes (from the review of c3c022c..6e0fd7b)
1. **(MEDIUM) A bad packet is taken for a bad card.** `video.rs` around 250 (`feed`): any error while `untried_card` is true switches the decoder to the processor. Only the "card did not take it" case (the ENOSYS-style return from decode.c) and a failed open may switch. An ordinary decode error returns `Err` as before and keeps the card.
2. **(MEDIUM) No test at the real screen size.** All test streams are 640x384 and single slice. Add a 1920x1080 stream (1080 is not a multiple of 16: coded 1088 with a crop) made with the setting that now ships, `sliced-threads=1:threads=4:bframes=0`, for H.264 and HEVC (HEVC on the AMD card as the README does). Keep them small (a few pictures of a still colour or simple pattern). Test on the processor AND on `hardware_card()`: the output is 1920x1080, and pixels at the middle, the top-left, the bottom row and the right column match the expected colour within 3 per channel. Update the README with the exact commands.
3. **(LOW) The 200 ms check measures nothing.** In `each_comes_out_at_once` (and its card twin) assert that `feed` itself returned within 200 ms, besides the picture being there.
4. **(LOW) A picture lost on a late error.** `decode.c` around 143: if `avcodec_receive_frame` gave one or more pictures and then an error, convert and return the picture already received; drop the error.
5. **(LOW) Size cap.** `Context::open`/`decode`: cap the area (for example 8192x8192 at most, and width*height at most 8192*4320), so the PC side cannot make the viewer reserve 1 GiB per picture.

## 4. Done, as checks written before building
1. **Fail first:** commit the new tests for fixes 1 to 3 before changing the code; run them on that commit and show which fail (fix 1: feed a P picture first to a fresh card decoder, then the stream: the decoder must still say it decodes on the card; fix 3: if it does not fail, say so). Exit codes and failing lines in the report. Fix 2's test may pass on the old code: then say so; it is a guard.
2. After the fixes: `cargo test -p homeport-viewer` in the `homeport-build` box, all pass; the card tests print `/dev/dri/renderD129`.
3. `tools/pc-still-delay.sh`, `FIX=0 tools/pc-still-delay.sh`, `ENC=HEVC FIX=0 tools/pc-still-delay.sh`: each worst <= 150 ms; report the 5 numbers.
4. `HOMEPORT_BUILD_DIR=/tmp/homeport-decode-build tools/check.sh` exit 0.
5. The Flatpak again, as in the piece's brief check 6 (copy to `~/.cache/homeport/decode-flatpak/src` after emptying it, `--jobs=8` in the copy only); bundle path and sha256.
Never delete, skip or loosen a test. If one seems wrong, report it.

## 5. Rules
- Build output only in `/tmp/homeport-decode-build` (and the Flatpak folder); empty it when done. /tmp is shared and close to full: never touch folders there that are not yours. At most 8 threads.
- No push, no devices, no writes under `~/.claude`; do not touch the running Homeport on this PC or the Spare PC.
- Commits on `feat/inapp-decode` only, as `Ravenor907 <Ravenor907@users.noreply.github.com>`, plain messages, no AI or co-author lines.
- Progress: after each step append `HH:MM <percent>% <plain words>` to `progress.log` in the worktree.
- Stop and ask (question at the top of `REPORT.md`, then end) if a file outside section 2 is needed or anything is irreversible.

## 6. Results and report
Overwrite `.agent-results.md` (first line `commit: <full hash>`, one line per command `$ <command> -> exit <code>`). New report at the top of `REPORT.md`, old one below a line: Ran (last lines of output), Device proof (none expected), Not verified, Changed beyond the brief, Commits.
