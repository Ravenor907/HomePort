# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-24 14:24, after 0.12 (update site still on 0.11, see step 0).
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-21-history.md.

## How to run this session
Routine steps (device check, release, installs) on the lighter model at low effort. The click bug (step 1) is debugging: stronger model. Switch sessions between steps, never while a build or check runs.

## 1. Where things stand
- HomePort: control the SteamOS PC from an Android phone (README.md). Repo github.com/Ravenor907/HomePort, branch `main`.
- **Released on GitHub: 0.12 (2026-11-24, commit 3ce0538).** One PC-side fix: with the monitor off (stand-in screen), KDE's portal refuses pointer positions beyond the size the stand-in had when sharing started (1920x1080) and the last row/column; taps in Touch mode and the zoomed-in pointer therefore clicked at the old spot. Homeport now sends the allowed part as an absolute move and the rest as a relative step (`split_move` in crates/host/src/portal.rs).
- **Installed and confirmed 0.12:** this PC (from the local package, service restarted 14:00), tablet, TV wake helper (running). **S25 still on 0.11** (not reachable over adb at 14:19; the phone app has no change in 0.12).
- **The update site is still on 0.11:** the Pages publish job in Ravenor907/HomePort-updates fails ("No artifacts named github-pages"): its `actions/upload-pages-artifact@v3` + `actions/deploy-pages@v4` no longer work together on GitHub (latest are v5 and v5). The v0.12 release with `update-site.tar.gz` is already in that repo; only the workflow needs the two version numbers changed, then `gh workflow run pages.yml --repo Ravenor907/HomePort-updates`. Changing CI needs the owner's OK (asked 14:24).
- **Evidence for 0.12:** `tools/check.sh` and the push gate pass; break test passed on the S8 (with REAL_PC=1) and the tablet on 3ce0538; on the real PC with the monitor off a tap at 90% of the picture left the pointer at the old spot on 0.11 and put it at 2304,1294 of 2560x1440 on 0.12.
- 0.11 (2026-11-22) holds the automatic keyboard, typing view, folding controls, sideways fixes; details in docs/handoffs/2026-11-21-history.md.
- **Not verified:** a real sleep and wake of the PC; the S25 on 0.12; motion smoothness; two-finger gestures on the upright touchpad; Game Mode.

## 2. Next steps, in order (plan and rules: memory "helper-stall-and-one-worker")
0. **Update site (S):** with the owner's OK, set the Pages workflow in Ravenor907/HomePort-updates to `actions/upload-pages-artifact@v5` and `actions/deploy-pages@v5`, run it, check `curl -s https://ravenor907.github.io/HomePort-updates/latest.json` says 0.12; then install 0.12 on the S25 when it is reachable.
1. **Owner feedback** (the owner uses it daily from the S25): read `homeport devlog` on the PC and the phone's dev log for anything they report.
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
