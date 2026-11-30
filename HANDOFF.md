# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-30 15:34: **0.15 released and live** on GitHub and the update site (`c1020a3` on `main`). Next: **0.16** (phone voice typing and microphone pass-through; write a short brief first).
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-30-history.md (and earlier dated files in docs/handoffs/).

## How to run this session
Routine steps (checks, release, installs) on a lighter model at low effort. Design, briefs and audio/protocol work (0.16 mic pass-through) on a stronger model at medium effort. Switch sessions only between steps, never while a build or check runs. Say **Main PC** and **Spare PC** in everything the owner reads.

## 1. Where things stand
- **HomePort:** control a SteamOS PC from an Android phone or another PC (`README.md`). Repo `github.com/Ravenor907/HomePort`, branch `main`.
- **Released: 0.15 (2026-11-30 15:32, commit `c1020a3`), on GitHub (`v0.15`) and on the update site (`Ravenor907/HomePort-updates` `v0.15`, `latest.json` verified showing `0.15`).**
  - **Phone 0.15:** upright full-screen picture and touchpad (`feat/upright-full`), 0.14 touch and automatic-keyboard fixes (`fix/touch-014`), S25-size emulator target (`TARGET=emu` in `tools/break-test.sh`), and the edge-handle touch-area fix (`U9`, row 46).
  - **PC to PC 0.15:** in-app video decoding through `libavcodec` on the graphics card where available, sliced x264 threads on CPU, AMD HEVC 1088-to-1080 padding crop, and still-screen extra repeats (`fix/pc-pointer` + `feat/inapp-decode`, rows 47 to 49).
  - **TV Wake Helper 0.15:** Android 14 foreground-service fix on TCL TVs (`e383568`, row 34).
  - **Security:** `curve25519-dalek` updated to `5.1.0` (`RUSTSEC-2026-0620`).
- **Evidence on `c1020a3` (2026-11-30 15:14 to 15:33):**
  - `~/.claude/hooks/run-checks.sh` passed in 84 s (`clippy`, all Rust workspace tests, PC debug build, Android debug build, `cargo audit`, `cargo deny`, `cargo shear`: 0 issues).
  - `tools/pc-still-delay.sh` passed on `/dev/dri/renderD129`: worst 17 ms (CPU H.264), `FIX=0` worst 18 ms, `ENC=HEVC FIX=0` worst 21 ms (limit 150 ms).
  - `TARGET=emu tools/break-test.sh` passed (50 ok, 4 wake lines skipped on emulator, 0 fail; 2 s filled slide: 2 janky of 116 frames).
  - **Installed:** Main PC updated to signed `0.15` Flatpak at 15:33 (commit `f4d1afb7`). S25 runs signed `0.15` from `1c58285` (owner confirmed upright feel on Nov 29) and will offer the published `0.15` (with the `U9` edge-handle fix) from the update site. Spare PC and TV helper pick up `0.15` from the update site.
  - **Not checked on `c1020a3`:** the 2-minute live `REAL_PC=1` desktop terminal check after the `U9` handle fix, `SIDEWAYS=1` emulator run on the merged commit (passed earlier on `e8d02de`), and row 34 TV emulator script on the `0.15` helper APK (helper code unchanged since `e383568`).

## 2. Next steps, in order
1. **0.16: Voice typing and microphone pass-through (owner requested 2026-11-30 15:00):** write a short brief (`docs/designs/briefs/0.16-voice-and-mic.md`) and review once before building:
   - **Piece A (S): Phone voice typing.** In `android/app/src/main/java/app/homeport/KeyInput.kt` lines 70-71, `InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD` causes Samsung Keyboard and Gboard to hide the voice-typing microphone key. Switch to plain text with suggestions off (keeping `setComposingText` and `commitText` diffing in `KeyInput.kt`) and verify on the emulator and S25 that both letter-by-letter typing, Backspace, and multi-word voice dictation work cleanly.
   - **Piece B (M): Microphone pass-through (phone to PC).** Capture mic audio on Android (`RECORD_AUDIO` permission asked only when the user turns the mic on, never by default), encode Opus frames in `phone-core`, send over a new QUIC stream/message in `crates/proto` (advertised in `Features` so older hosts/phones stay compatible), and feed a virtual PipeWire audio source on the PC (`crates/host`), with a clear Mic on/off toggle in the phone's controls panel and clean teardown on disconnect.
2. **Open question from 0.15:** upright, two fingers move the zoomed picture instead of scrolling the PC (pinch out first to scroll). Ask only if the owner brings it up.
3. **Small polish backlog:** inside Flatpak `/etc/hostname` is missing so PCs announce `"SteamOS PC"` instead of their real name (`Main PC`, `Spare PC`); `homeport run` ignores SIGTERM outside the service (row 10); one-time `cargo fmt` pass + check in `tools/check.sh`.
4. **Weekly method review** (`~/Projects/Random/tasks/method-review-due.md`, due 2026-11-29): run when the owner asks.

## 3. One-command tools
- `tools/check.sh`: clippy, workspace tests, PC debug build, Android debug build in `/tmp/homeport-build`.
- `~/.claude/hooks/run-checks.sh`: `tools/check.sh` plus `cargo audit`, `cargo deny` and `cargo shear`; required before every push to `main`.
- `TARGET=emu tools/break-test.sh`: S25-size Android 14 emulator break test in RAM (`SIDEWAYS=1` for landscape; `REAL_PC=1` opens a terminal on Main PC for ~2 min, ask the owner first).
- `tools/pc-still-delay.sh`: PC-to-PC still-screen delay check (`FIX=0`, `ENC=HEVC FIX=0`).
- `tools/release.sh`: runs tests, builds signed Flatpak + phone APK + TV helper APK, publishes to GitHub and `Ravenor907/HomePort-updates`.
- `flatpak run --command=homeport io.github.ravenor907.Homeport devlog`: PC developer log.

## 4. Rules that matter here
- Only the S25 and the desktops (Main PC, Spare PC) matter now: test on the S25-size emulator (`TARGET=emu`) first, then install on S25. Never touch the Lenovo tablet or S8 unless told.
- Build output goes in `/tmp/homeport-*` (RAM) and is cleaned up when done; up to 32 threads across all jobs (`pc` skill).
- One piece of work, one short-lived branch, merged with `--ff-only`. Commits as `Ravenor907 <Ravenor907@users.noreply.github.com>`, no AI mentions, no em dashes anywhere.

## 5. Other locations
- Signing keys: `~/.config/homeport/android-signing.keystore` + `.pass`, Flatpak GPG `~/.config/homeport/flatpak-gpg` (names only; encrypted backups in `~/Projects/Random/vault/`).
- Toolchain: `~/.local/share/homeport-toolchain`. Installed Flatpak data: `~/.var/app/io.github.ravenor907.Homeport/`.
- Old merged 0.15 worktrees under `~/Projects/Homeport-wt/` (`touch-014`, `emu-target`, `upright-full`, `pc-pointer`, `inapp-decode`): all merged into `main` (`c1020a3`), safe to remove later.

## 6. How to rebuild on a new machine
Clone `https://github.com/Ravenor907/HomePort.git` (`main`). Create the `homeport-build` Debian 13 distrobox (`README.md`, plus `libavcodec-dev libavutil-dev libswscale-dev ffmpeg mesa-va-drivers`), run `tools/setup-android-toolchain.sh`, restore the signing keys from the vault into `~/.config/homeport/`, and verify with `tools/check.sh` and `TARGET=emu tools/break-test.sh`.
