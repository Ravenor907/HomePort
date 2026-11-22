# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-22 09:30. Start the next session inside a HomePort project (it can post pictures there).
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-21-history.md.

## How to run this session
Routine steps (device check, release, installs) on the lighter model at low effort. The click bug (step 1) is debugging: stronger model. Switch sessions between steps, never while a build or check runs.

## 1. Where things stand
- HomePort: control the SteamOS PC from an Android phone (README.md). Repo github.com/Ravenor907/HomePort, branch `main`.
- **Released:** 0.9 (on GitHub, the update site, PC, S25, TV helper, tablet).
- **Ready, NOT released (main, local commits up to 46d4b1a; version says 0.10):** dev log on PC and phone; PC retries a click KDE refuses (first click after a PC restart was refused, owner-reported 2026-11-21); owner-approved layout (sideways controls card, upright mode with touchpad, picture follows typing with a "Typed:" strip); hold-to-wake on the PC icon with Online / Asleep or off / last online on each card; faster wake (sends at once, resends at 3, 8, 15 s); End Session = small round button held 3 s; disconnect screen stacked buttons and plain message; Enter pairs.
- **Evidence:** `tools/check.sh` passes; full break test passes on the S8 (17 checks, recorded for 46d4b1a). S25 break test: first 8 checks passed twice, both runs stopped when the owner used the phone (by design).
- **PC state:** HomePort runs with `RUST_LOG=…debug` set via `systemctl --user set-environment` (until the PC restarts); `net.ipv4.ip_unprivileged_port_start=7` until restart (for the wake listener).

## 2. Next steps, in order (follow the plan in memory "helper-stall-and-one-worker")
0. **State 2026-11-22 09:30:** released 0.10 is on all devices. On main, NOT released: zoom fix + upright auto-hiding card with blue lock (b193a94), automatic keyboard PC side (a065d15, proven on this PC). On branch `wip/auto-keyboard-phone` (5df8fb3), UNFINISHED and NOT TESTED: automatic keyboard phone side (round "A" toggle, Settings switch), the Android 14 crash fix for the debug zoom receiver (SessionActivity ~573: the test copy crashed on the S25), break-test changes (TARGET required, S25_CONSENT, DND, keyboard not counted as leaving).
1. **Break-test upgrade (S), before anything else:** apply `~/.cache/homeport/patch-break-test.py tools/s25-break.sh` on the wip branch (adds TARGET=tab for the Android 14 tablet with TAB_PATTERN from memory at run time, crash-log check, cleanup trap); review it; commit.
2. **Finish the phone side (M):** one builder, alone in the repo, with a 10-minute stall alarm. check.sh, commit, break test on S8 AND tablet on that commit.
3. **One S25 run** with the owner's yes (25 s delay, owner puts the phone down; don't open the Claude app during it).
4. **Publish ask** (0.11), then update all devices.
5. Not verified: real sleep/wake, sideways card on a real phone, motion smoothness, click-retry on the owner's PC (read `homeport devlog`).

## 3. One-command tools
- `tools/device-check.sh`: the full break test on the S8 (records a pass for the release gate). `tools/s25-break.sh`: the same on the S25 (owner's consent each run).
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
