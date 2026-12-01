# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-12-01 13:25: **0.17 released and live** on GitHub (`v0.17`) and the update site (`06ca01e` on `main`).
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-30-history.md (and earlier dated files in docs/handoffs/).

## How to run this session
Routine steps (checks, release, installs) on a lighter model at low effort. Design, briefs and audio/protocol work on a stronger model at medium effort. Switch sessions only between steps, never while a build or check runs. Say **Main PC** and **Spare PC** in everything the owner reads.

## 1. Where things stand
- **HomePort:** control a SteamOS PC from an Android phone or another PC (`README.md`). Repo `github.com/Ravenor907/HomePort`, branch `main`.
- **Released: 0.17 (2026-12-01, commit `06ca01e`), on GitHub (`v0.17`) and on the update site (`Ravenor907/HomePort-updates` `v0.17`, `latest.json` verified showing `0.17`).**
  - **Automatic microphone pass-through (`Store.kt`, `MainActivity.kt`, `SessionActivity.kt`):** ON by default, with a **Turn microphone on automatically** setting under **Sound** and a labeled `Mic on` / `Mic off` button in **Controls**.
  - **Tab S9 FE video decoder fix (`Decoder.kt`, `SessionActivity.kt`):** progressive fallback when tuned or low-latency decoder formats fail `configure` (verified live on Tab S9 FE).
  - **Flatpak hostname (`crates/host/src/config.rs`):** falls back to `/proc/sys/kernel/hostname` when `/etc/hostname` is missing so fresh installs announce the real PC name instead of `"SteamOS PC"`.
  - **Clean `SIGTERM` shutdown (`crates/host/src/main.rs`):** `homeport run` exits cleanly within 2 s on `SIGTERM` outside systemd and cleans up its control socket.
- **Evidence on `06ca01e`:**
  - `~/.claude/hooks/run-checks.sh` passed (`clippy`, all Rust workspace tests, PC debug build, Android debug build, `cargo audit`, `cargo deny`, `cargo shear`: 0 issues).
  - `TARGET=emu tools/break-test.sh` passed upright (`0` fail, including `U12` mic stream/mute and `U13` auto-mic).
  - **Installed:** signed `0.17` is installed on **Main PC** (`Version: 0.17`, service restarted), **Tab S9 FE** (`versionCode=17`, plus `Homeport-0.17.apk` pushed to `/sdcard/Download/`), **Lenovo tablet** (`versionCode=17`), and **TCL TV** Wake Helper (`versionCode=17`).
  - **Not yet installed:** **Spare PC** (`192.168.1.230` unreachable over SSH, likely asleep/off) and **S25 Ultra** (not visible over ADB or mDNS); both can update from `0.17` on the update site or from `~/.cache/homeport/builders/Homeport-0.17-06ca01e.*`.

## 2. Next steps, in order
1. **Spare PC and S25 Ultra `0.17` install (when reachable):** install `~/.cache/homeport/builders/Homeport-0.17-06ca01e.flatpak` (or run `homeport update`) on **Spare PC**, and let **S25 Ultra** update in-app from the `0.17` update site or install `Homeport-0.17-06ca01e.apk` over ADB.
2. **Small polish backlog:** one-time `cargo fmt` pass + check in `tools/check.sh`.
3. **Weekly method review** (`~/Projects/Random/tasks/method-review-due.md`, due 2026-11-29): run when the owner asks.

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

## 6. How to rebuild on a new machine
Clone `https://github.com/Ravenor907/HomePort.git` (`main`). Create the `homeport-build` Debian 13 distrobox (`README.md`, plus `libavcodec-dev libavutil-dev libswscale-dev ffmpeg mesa-va-drivers`), run `tools/setup-android-toolchain.sh`, restore the signing keys from the vault into `~/.config/homeport/`, and verify with `tools/check.sh` and `TARGET=emu tools/break-test.sh`.
