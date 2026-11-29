# Brief: PC to PC, decode inside the app (feat/inapp-decode)

## 1. Outcome (owner's words)
After the still-screen fix (22:37): "it actually works pretty good, it's still very laggy compared to the phone to PC". The owner said yes at 22:39 to decoding inside the app.
When it works: moving the mouse in the Spare PC's start menu from this PC's Homeport window, the highlight keeps up with the arrow about as well as it does from the phone.

## 2. What is known, and what you own
**Today (`crates/viewer/src/video.rs` on this branch):** the viewer starts the `ffmpeg` program and pipes the raw stream into it; ffmpeg hands back raw RGBA through a second pipe. Measured: ffmpeg's stream reader holds each picture until later ones arrive (with end markers: one picture; at 60 pictures a second about 17 to 33 ms; on a still screen the PC side now sends 6 repeats to push it out). Then the window (`crates/app/src/remote.rs`, `view`) turns each 8 MB RGBA picture into an egui image with `ColorImage::from_rgba_unmultiplied` (a per-pixel pass on the processor) and uploads it.
The phone hands each whole picture to Android's decoder: no hold.

**The change (piece 1 of 3; pieces 2 and 3 are not yours):**
1. **Decode in the process with ffmpeg's libraries** (libavcodec, libavutil, libswscale). A small C file, `crates/viewer/src/decode.c`, compiled by the `cc` crate (already in Cargo.lock; add it to the viewer's build-dependencies), behind a few plain functions, for example:
   - `hp_open(codec, render_node_or_null)`: finds the H.264 or HEVC decoder, sets `AV_CODEC_FLAG_LOW_DELAY`; on the processor 4 slice threads (`thread_type = FF_THREAD_SLICE`; never frame threads, they hold pictures); with a render node, a VAAPI device (`av_hwdevice_ctx_create`) and a `get_format` that picks `AV_PIX_FMT_VAAPI`.
   - `hp_decode(ctx, data, len, out_rgba, out_stride)`: `avcodec_send_packet` with the whole picture, then `avcodec_receive_frame`; a hardware picture is copied back with `av_hwframe_transfer_data`; then `sws_scale` to RGBA (BT.709, limited range in, as the PC side sends; keep the conversion the current ffmpeg command gives, so colours do not change). Returns 1 for a picture, 0 for none yet, negative for an error.
   - `hp_close(ctx)`.
   The C must compile against ffmpeg 6.1 (GitHub's Ubuntu 24.04), 7.1 (the Debian 13 build box) and 8.0 (the Flatpak SDK 26.08, which has the headers and `.pc` files). Use only calls that exist in all three. `build.rs` finds them with `pkg-config` (as it already does for opus and PulseAudio).
2. **Keep `Decoder`'s outside the same** (`start`, `start_on`, `feed`, `LatestFrame`, `Frame`), so `crates/viewer/src/lib.rs`, `crates/viewer/examples/view.rs` and `crates/host/examples/still_delay.rs` need at most small changes. `feed` decodes at once on the caller's thread and puts the picture in `LatestFrame`, then calls `woke`. A decode error returns `Err` (the caller already asks for a new full picture).
3. **Pictures straight into egui's format:** `Frame` carries the pixels as egui needs them, so the window builds the `ColorImage` without a per-pixel pass (the alpha is always 255, so RGBA is already "premultiplied": write into a `Vec<Color32>` or use `ColorImage::from_rgba_premultiplied` only if it does not copy per pixel; read `epaint-0.37.0/src/image.rs` in `~/.cargo/registry/src/*/`). The viewer crate must not depend on egui: if that needs egui, give `Frame` a `Vec<[u8; 4]>` and convert by a cast (`bytemuck` is in Cargo.lock if eframe pulls it; check) in `remote.rs`.
4. **Choosing the card:** `hardware_card()` no longer runs `ffmpeg` programs: try each `/dev/dri/renderD*` in order by opening the VAAPI device and the decoder in process, remember the first that works (today's rule; this PC: `renderD128` Intel fails with `LIBVA_DRIVER_NAME=radeonsi`, `renderD129` AMD works). If the hardware path fails on the first real picture, fall back to the processor once and log it.
5. **Stage times in the dev log:** `Frame` gets the time its compressed picture arrived and the time it was decoded; `remote.rs` notes when it handed the picture to egui. While connected, every 10 s one log line: pictures, middle and worst of arrival to decoded, and of arrival to handed to egui, in ms. This is the measurement on the owner's real window.
6. **Remove what is no longer used:** the end-marker functions and their tests, `without_end_markers`, the pipes, the `ffmpeg` program probe. The end-marker byte tests go with the code they test.

**Files you own:** `crates/viewer/src/video.rs`, new `crates/viewer/src/decode.c`, `crates/viewer/build.rs`, `crates/viewer/Cargo.toml`, small changes in `crates/viewer/src/lib.rs`, `crates/viewer/examples/view.rs`, `crates/host/examples/still_delay.rs`, `crates/app/src/remote.rs` (only the picture hand-over and the timing line), `tools/pc-still-delay.sh`, test data under `crates/viewer/tests/data/` (small, made by a command written in a README there), `.github/workflows/release.yml` (one change: add `libavcodec-dev libavutil-dev libswscale-dev` to the apt line), `README.md` (the build box's `apt-get install` line: the same three plus `ffmpeg mesa-va-drivers`), `docs/qa/regressions.md` (one row).
**Read first:** this brief; `crates/viewer/src/video.rs`, `crates/viewer/build.rs`, `crates/viewer/src/lib.rs` (lines 300 to 370 and `start_decoder`), `crates/app/src/remote.rs` (`view`, lines 380 to 425), `crates/host/examples/still_delay.rs`, `tools/pc-still-delay.sh`, `packaging/flatpak/io.github.ravenor907.Homeport.yml`.
**Out of scope:** keeping the picture on the graphics card (piece 3), NV12 textures and a colour shader (piece 2), the PC side's encoder, the phone app, the Flatpak manifest (it should need no change: say so if it does, and stop), installing anything on any PC, pushing.
**Running at the same time:** a builder on `feat/upright-full` (worktree `~/Projects/Homeport-wt/upright-full`, Android code, an emulator) and maybe its verifier. Never touch that worktree, `/tmp/homeport-build` or the emulator. Your build folder: `/tmp/homeport-decode-build` only (`HOMEPORT_BUILD_DIR=/tmp/homeport-decode-build tools/check.sh`). At most 8 threads (`-j8`, `CARGO_BUILD_JOBS=8`).
**Already set up for you (by the coordinator):** the `homeport-build` box has `libavcodec-dev libavutil-dev libswscale-dev ffmpeg mesa-va-drivers`.

## 3. Done, as checks written before building
1. **Fail first:** a test in `crates/viewer/src/video.rs` that feeds ONE picture (the first picture of a test stream: parameter sets and a full picture) and then nothing; its decoded picture must be in `LatestFrame` within 200 ms. Then the next 4 pictures, 300 ms apart: each must be decoded within 200 ms of being fed, before the next is fed. For H.264 and for HEVC. Commit the test alone first, run it on the old pipe decoder (the box now has `ffmpeg`), and show it failing (exit code and the failing line in the report). Then the change.
2. **Colours:** a test that decodes a test stream of one solid colour (for example `color=c=0x3366cc`, BT.709 limited range as the PC side sends) and finds the middle pixel within 6 of the expected RGB on each channel, H.264 and HEVC. Also run it once on the old code and report the old code's numbers (colours must not change).
3. **Hardware path:** the same test as check 1, on `hardware_card()`, must print the card it ran on. In the box on this PC expected: `/dev/dri/renderD129`. Where no card works (GitHub) it prints "no card, skipped" and passes; the verifier checks it ran here.
4. **End to end:** `tools/pc-still-delay.sh` (change it to build AND run inside the `homeport-build` box, since the binary now links the box's ffmpeg libraries): worst of 5 changes **150 ms or less**, as before; also report the middle. Then `FIX=0 tools/pc-still-delay.sh` (the PC side's repeats off): with in-process decoding the worst must now ALSO be 150 ms or less (today it is about 5000 ms: proof the viewer holds nothing). Build into `/tmp/homeport-decode-build` only.
5. `HOMEPORT_BUILD_DIR=/tmp/homeport-decode-build tools/check.sh` passes (exit 0).
6. **The Flatpak builds:** the script builds inside the folder it runs in, and Flathub's builder cannot see `/tmp`, so copy the committed worktree to `~/.cache/homeport/decode-flatpak/src` (`git archive HEAD | tar -x -C ...`, as was done for the last fix) and run `tools/build-flatpak.sh` there with `--jobs=8` added to its flatpak-builder call in the copy only; exit 0, and `flatpak run --command=sh` on the built bundle is NOT needed: the coordinator installs and measures. Report the bundle's path and sha256. If the build is too heavy next to the other builder, say so and stop at check 5.
7. **Regression row** in `docs/qa/regressions.md`: "PC to PC: the viewer's decoder holds pictures back", command: check 4 with `FIX=0`.

Tests define correctness: never delete, skip or loosen a check above; if one seems wrong, report it.

## 4. Rules
- Build output only in `/tmp/homeport-decode-build` (and the Flatpak folder named in check 6); empty it when done. At most 8 threads.
- No push; no writes under `~/.claude`; no devices (no adb, no phone, no emulator); do not restart or touch the running Homeport on this PC or the Spare PC.
- Commits: `Ravenor907 <Ravenor907@users.noreply.github.com>`, plain messages, no AI or co-author lines. Commit on `feat/inapp-decode` only.
- Progress: after each step append `HH:MM <percent>% <plain words>` to `progress.log` in the worktree (not committed).
- **Stop and ask** (write the question at the top of `REPORT.md` and end) if: a protocol change is needed, a file outside your list is needed, the Flatpak manifest must change, a library licence other than LGPL/GPL/MIT/Apache would be added, or anything is irreversible.

## 5. Results and report
Before stopping write `.agent-results.md` at the top of the worktree: `commit: <full hash>`, then one line per check command, `$ <command> -> exit <code>`. Then `REPORT.md`: **Ran** (each command and its last lines), **Device proof** (none expected: say so; the numbers of check 4 with the commit), **Not verified**, **Changed beyond the brief**, **Commit(s)**.

## 6. Later pieces (not yours; for the record)
- Piece 2: hand NV12 planes to the window and convert colours in a shader (egui paint callback with glow): about 3 MB per picture instead of 8, no `sws_scale`.
- Piece 3: keep the picture on the graphics card (VAAPI surface exported as DRM PRIME, imported as an EGL image), as mpv does.
- Which one is worth it is decided from the stage times of item 5.
