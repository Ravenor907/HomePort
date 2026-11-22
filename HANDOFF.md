# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-21 22:40, by the HomePort coordinator session.
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-21-history.md.

## How to run this session
Routine steps (device check, release, installs) on the lighter model at low effort. The click bug (step 1) is debugging: stronger model. Switch sessions between steps, never while a build or check runs.

## 1. Where things stand
- HomePort: control the SteamOS PC from an Android phone (README.md). Repo github.com/Ravenor907/HomePort, branch `main`.
- **Released:** 0.9 (2026-11-21) on GitHub and the update site. Installed: PC 0.9, S25 phone app 0.9, TV wake helper 0.9, tablet phone app 0.9.
- **Not released yet (main, local commits):** the developer log on PC (`homeport devlog`) and phone (Settings → Developer log; `adb shell cat /sdcard/Android/data/app.homeport/files/devlog/app.log`), the S8 device check and the release gate.
- **Open bug, owner-reported 2026-11-21:** taps from the S25 don't click on the PC. The phone sends clicks correctly (S8 against a test PC, both modes). Suspect: the PC restarted at 21:46 with the monitor off, so HomePort shares the stand-in screen; KDE may drop clicks there. Not proven.

## 2. Next steps, in order
1. **Click bug (M):** ship the dev log (step 3), then have the owner reconnect from the S25 and tap once; read `flatpak run --command=homeport io.github.ravenor907.Homeport devlog` and `journalctl --user -u io.github.ravenor907.Homeport.service` for "input not delivered". Restarting the PC service needs the owner's OK (the PC's safety check blocks it).
2. **Device check (S):** `tools/device-check.sh` must pass on the commit to release. Then walk docs/qa/regressions.md (row 1 needs the real PC: ask the owner first).
3. **Release 0.10 (S):** bump Cargo.toml, both build.gradle.kts, metainfo, RELEASE_NOTES.md; commit, push, `tools/release.sh`. Owner already approved releasing fixes; say what wasn't verified.
4. **SIGTERM bug (S):** `homeport run` ignores SIGTERM outside the service (regressions.md row 10).

## 3. One-command tools
- `tools/device-check.sh`: S8 + test PC; taps arrive as clicks, panel reachable; records the commit for the release gate.
- `tools/release.sh`: tests, builds, signs, publishes to GitHub and the update site (refuses without a passed device check).
- `tools/build-android.sh`: phone app and wake helper.
- `homeport devlog` (PC), phone Settings → Developer log → Share.

## 4. Rules that matter here
- The owner is never the first real device: device-check plus the regression list before anything reaches the S25 or the PC.
- Owner allows installing/updating HomePort on the S25, tablet and TV (2026-11-21). Tablet: Wi-Fi only, `tab`. S25: test-devices skill, s25.md.
- Build output in `~/.cache/homeport/...` (a hook blocks /tmp, though ~/.claude/CLAUDE.md says /tmp: unresolved, ask the owner). At most 28 threads.
- Versions are two-part (0.9, 0.10). Commits by Ravenor907, no AI mentions, straight to main.

## 5. Other locations
- Signing keys: `~/.config/homeport/android-signing.keystore` + `.pass`, update key `~/.config/homeport/flatpak-gpg` (names only; keep them).
- Toolchain: `~/.local/share/homeport-toolchain`. PC settings: `~/.var/app/io.github.ravenor907.Homeport/`.

## 6. How to rebuild on a new machine
Clone `https://github.com/Ravenor907/HomePort.git` (main has everything once pushed). Needs the `homeport-build` distrobox (Debian, Rust + cargo-ndk), `tools/setup-android-toolchain.sh`, and the signing keys above restored from the vault. Verify: `tools/device-check.sh`.

**Checks (2026-11-22):** `tools/check.sh` runs clippy, all Rust tests, the PC build and the phone debug build (about 80 s). A push to main is refused unless `~/.claude/hooks/run-checks.sh` passed on that exact commit. Not yet in it: `cargo fmt --check` (the code has never been formatted; 508 differences).
