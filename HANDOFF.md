# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-30 16:57: **0.16 released and live** on GitHub (`v0.16`) and the update site (`2c2dd79` on `main`).
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-30-history.md (and earlier dated files in docs/handoffs/).

## How to run this session
Routine steps (checks, release, installs) on a lighter model at low effort. Design, briefs and audio/protocol work on a stronger model at medium effort. Switch sessions only between steps, never while a build or check runs. Say **Main PC** and **Spare PC** in everything the owner reads.

## 1. Where things stand
- **HomePort:** control a SteamOS PC from an Android phone or another PC (`README.md`). Repo `github.com/Ravenor907/HomePort`, branch `main`.
- **Released: 0.16 (2026-11-30 16:56, commit `2c2dd79`), on GitHub (`v0.16`) and on the update site (`Ravenor907/HomePort-updates` `v0.16`, `latest.json` verified showing `0.16`).**
  - **Scrolling while zoomed (`Gestures.kt`):** two-finger slide in Trackpad mode now always scrolls the PC even while zoomed in (including upright full-screen mode and pinched-in sideways view), without having to pinch out first.
  - **Voice typing (`KeyInput.kt`):** removed `TYPE_TEXT_VARIATION_VISIBLE_PASSWORD` so Samsung Keyboard and Gboard show their voice-dictation microphone button; composing revisions count Unicode code points cleanly.
  - **Microphone pass-through (`MicRecorder.kt`, `crates/proto`, `crates/host/src/mic.rs`, `mic.c`):** off by default; tapping the round Microphone button in the phone controls streams Opus audio (`VOICE_COMMUNICATION` echo-cancelled) to a virtual PipeWire source (`"Phone Microphone (Homeport)"`) on the PC, with a `"Mic on · tap to mute"` top bar.
- **Evidence on `2c2dd79`:**
  - `~/.claude/hooks/run-checks.sh` passed in 71 s (`clippy`, all Rust workspace tests, PC debug build, Android debug build, `cargo audit`, `cargo deny`, `cargo shear`: 0 issues).
  - `cargo test -p homeport-host mic::tests` passed end to end against PipeWire.
  - `TARGET=emu tools/break-test.sh` passed upright (54 ok, 0 fail, including `U10` zoomed two-finger scroll, `U11` keyboard field, `U12` live Opus mic stream and mute) and `SIDEWAYS=1` passed (21 ok, 0 fail).
  - **Installed:** signed `0.16` is installed on **Main PC** (16:33), **S25** (16:33), **Spare PC** (16:50), **Lenovo tablet** (16:50), and **TCL TV** Wake Helper (16:50).
  - **Not yet installed:** **Galaxy Tab S9 FE** (unreachable on `adb` at 16:50; will update itself from the update site or can be installed once Wireless debugging / USB is enabled).

## 2. Next steps, in order
1. **Tab S9 FE 0.16 install (when reachable):** install `~/.cache/homeport/builders/Homeport-0.16-2c2dd79.apk` (or let it auto-update from `0.16` on the update site).
2. **Real-hand S25 verification:** confirm Samsung Keyboard's voice-dictation mic key and live mic pass-through into a call/app on Main PC feel clean.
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
- Only the S25 and the desktops (Main PC, Spare PC) matter for routine dev: test on the S25-size emulator (`TARGET=emu`) first, then install on S25.
- Build output goes in `/tmp/homeport-*` (RAM) and is cleaned up when done; up to 32 threads across all jobs (`pc` skill).
- One piece of work, one short-lived branch, merged with `--ff-only`. Commits as `Ravenor907 <Ravenor907@users.noreply.github.com>`, no AI mentions, no em dashes anywhere.

## 5. Other locations
- Signing keys: `~/.config/homeport/android-signing.keystore` + `.pass`, Flatpak GPG `~/.config/homeport/flatpak-gpg` (names only; encrypted backups in `~/Projects/Random/vault/`).
- Toolchain: `~/.local/share/homeport-toolchain`. Installed Flatpak data: `~/.var/app/io.github.ravenor907.Homeport/`.
- Old merged 0.15 worktrees under `~/Projects/Homeport-wt/` (`touch-014`, `emu-target`, `upright-full`, `pc-pointer`, `inapp-decode`): all merged into `main`, safe to remove later.

## 6. How to rebuild on a new machine
Clone `https://github.com/Ravenor907/HomePort.git` (`main`). Create the `homeport-build` Debian 13 distrobox (`README.md`, plus `libavcodec-dev libavutil-dev libswscale-dev ffmpeg mesa-va-drivers`), run `tools/setup-android-toolchain.sh`, restore the signing keys from the vault into `~/.config/homeport/`, and verify with `tools/check.sh` and `TARGET=emu tools/break-test.sh`.
