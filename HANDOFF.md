# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-22 12:25, after releasing 0.11. Start the next session inside a HomePort project (it can post pictures there).
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-21-history.md.

## How to run this session
Routine steps (device check, release, installs) on the lighter model at low effort. The click bug (step 1) is debugging: stronger model. Switch sessions between steps, never while a build or check runs.

## 1. Where things stand
- HomePort: control the SteamOS PC from an Android phone (README.md). Repo github.com/Ravenor907/HomePort, branch `main`.
- **Released: 0.11 (2026-11-22)** on GitHub and the update site. Installed and confirmed: this PC (service restarted into it, KDE keyboard helper on), S25 phone app, tablet phone app, TV wake helper.
- 0.11 holds everything from 2026-11-21/22: dev logs, click retry, upright mode with touchpad, folding controls with lock, compact sideways card, hold-to-wake with Online/Asleep status, round hold-to-end, automatic keyboard (PC helper `homeport-im` + phone, round "A" toggle, Settings switch; any tap while a text box on the PC has focus opens it), typing view (zoom to readable text, fills the room upright, one slim row sideways with a fixed Close button), zoom fix, sideways screens scroll.
- **Evidence for the released code (a395245):** `tools/check.sh` and the push gate (incl. the new supply-chain checks) pass; break test passed on the S8 (upright and sideways) and the tablet (Android 14). The S25 passed the full break test on b6d563c (before the keyboard-on-tap, typing-view and sideways fixes). Real-PC part (REAL_PC=1) passed on 6eb7ebf: helper in KDE, tap opens keyboard, typing arrives, clicks delivered.
- **Not verified:** a real sleep and wake of the PC; the final typing view and sideways layout on the S25 itself; motion smoothness on a real screen; two-finger gestures on the upright touchpad; Game Mode (automatic keyboard is n/a there).

## 2. Next steps, in order (plan and rules: memory "helper-stall-and-one-worker")
1. **Owner feedback on 0.11** (the owner uses it daily from the S25): read `homeport devlog` on the PC and the phone's dev log for anything they report.
2. **Open question for the owner:** hold-to-wake still asks for the fingerprint after the hold when "Confirm before waking a PC" is on (the default). Turn the default off?
3. **SIGTERM bug (S):** `homeport run` ignores SIGTERM outside the service (regressions.md row 10).
4. **adb-keep:** it connects the S25 by IP as a duplicate of its named connection; `tools/break-test.sh` and the S25 guard hook expect the named form (fix: skip when the model is already connected).

## 3. One-command tools
- `tools/check.sh`: clippy, tests, PC build, Android debug build. `~/.claude/hooks/run-checks.sh`: the same plus supply-chain checks; required before every push.
- `tools/break-test.sh`: the break test on a real device against a test PC. `TARGET=s8` (= `tools/device-check.sh`), `TARGET=tab TAB_PATTERN=<from memory>`, `TARGET=s25 S25_CONSENT=yes` (ask the owner before EVERY run; they must leave the phone on the test screen). `SIDEWAYS=1` turns the S8/tablet sideways. `REAL_PC=1 TARGET=s8` adds the real-PC check (opens a full-screen terminal for about 20 s; ask first). `ONLY=real` runs just that part. Needs UDP 7/9 open for the run: `sudo sysctl net.ipv4.ip_unprivileged_port_start=7; sudo firewall-cmd --add-port=7/udp --add-port=9/udp` (undo after; sudo password is in the vault, "PC admin").
- `tools/release.sh`: publishes; refuses unless the break test passed on the S8 AND the tablet or S25 for this code.
- `homeport devlog` (PC), phone Settings → Developer log → Share; `homeport textfocus on|off|status`.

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
