# HomePort hand-off: read this to take over (kept current after every finished task)
**Last updated:** 2026-11-24 19:13: 0.14 built and put on the owner's S25 on their word, NOT released; all testing stopped until the owner says how it feels.
**On the Desktop:** ~/Desktop/Handoffs/HomePort.md links here. Off-PC copy: Ravenor907/Random handoffs/HomePort.md.
**Owner:** Ravenor907 (non-technical; follow ~/.claude/CLAUDE.md). Full detail: docs/handoffs/2026-11-21-history.md.

## How to run this session
Routine steps (device check, release, installs) on the lighter model at low effort. The click bug (step 1) is debugging: stronger model. Switch sessions between steps, never while a build or check runs.

## 1. Where things stand
- HomePort: control the SteamOS PC from an Android phone (README.md). Repo github.com/Ravenor907/HomePort, branch `main`.
- **Released: 0.13 (2026-11-24 17:12, commit 866a465), on GitHub and on the update site.** PC-side fix for a fault 0.12 caused: with the monitor off (stand-in screen), KDE's portal refuses pointer positions beyond the stand-in's first size (1920x1080). 0.12 reached them by jumping to the nearest accepted spot and back on every move; KDE's "shake to find the pointer" then showed a giant pointer near the right and lower edges. 0.13 remembers where it last put the pointer (2 s) and goes on by small relative steps (`plan_move` in crates/host/src/portal.rs); at most one jump when it has to find its place again. The phone app only gained a dev-log line ("PC says its pointer is visible / not visible").
- **Installed 0.13:** tablet and TV wake helper (17:13, confirmed by version). This PC runs a 0.13 built locally at 16:03 from the same PC-side code; its own updater should swap to the published copy when no phone is connected (check `flatpak info io.github.ravenor907.Homeport`, commit 42c778de). **S25: still 0.11**, away from home Wi-Fi at 17:13; it updates itself from the update site, or install when reachable.
- **Update site works again** (Ravenor907/HomePort-updates, owner's OK 16:34): the publish job got `actions: read`, the v5 upload/deploy steps and a 20 s wait before deploying. GitHub sometimes does not list the uploaded site yet ("No artifacts named github-pages"); `gh run rerun <id> --repo Ravenor907/HomePort-updates --failed` fixed the one time it still happened (17:12, before the wait was added; the wait itself is untested).
- **Evidence for 0.13 (all on 002c546, the tested code):** `tools/check.sh` and the push gate pass; break test passed on the S8 with REAL_PC=1 (53 ok) and on the tablet (30 ok). On the real PC with the monitor off: taps at 40/40, 90/50, 50/90 % put the pointer there; a drag along the lower edge follows the finger with 1 jump; zoomed in 3x, pictures of the phone show the pointer 16 px tall in the middle and at the lower-left, lower-right and right edge (27 px at 5x, so the check sees size). The owner's recording of 0.12 measures 80 to 84 px (at half the picture width).
- **Not proven:** the new picture check was never run against 0.12 itself (putting 0.12 back on the PC was blocked by the safety guard). **Seen, not chased:** during the real-PC check the PC reports its pointer "not visible" about 5 s after it stops moving and visible again on the next move (phone dev log); unknown whether that is KDE, Konsole or Homeport.
- 0.11 (2026-11-22) holds the automatic keyboard, typing view, folding controls, sideways fixes; details in docs/handoffs/2026-11-21-history.md.
- **Not verified:** a real sleep and wake of the PC; the S25 on 0.13; motion smoothness; two-finger gestures on the upright touchpad; Game Mode.

## 2. Next steps, in order (plan and rules: memory "helper-stall-and-one-worker")
0a. **0.14 is waiting for the owner's verdict (19:13).** Branch `fix/touch-014` (worktree `~/Projects/Homeport-wt/touch-014`, commit 63674d9, brief `docs/designs/briefs/0.14-touch-and-keyboard.md`) fixes A, B and C below in `Gestures.kt` and `SessionActivity.kt` and adds checks N1 to N6 to the real-PC part of `tools/break-test.sh`. The builder reported N1 to N6 passing on the S8 at 19:06 (its own word; it was stopped before writing its results file). The owner then said: "Install it on my s25, stop all other testing I will tell you if it's good or not". Done 19:12: signed 0.14 (versionCode 14) installed on the S25 over wireless debugging. **Not done:** full break test on the S8 and tablet, verifier, review, merge, release (other devices are on 0.13). The owner said no to a hint line over the picture ("Slide here to move the pointer"). If the owner says it is good: run the gate on S8 and tablet, merge with `--ff-only`, run-checks, push, `tools/release.sh`. Test ports 7/9 are closed again.
0. **Fix what the human-style check found (2026-11-24 17:58 to 18:15, released 0.13 app on the S8, upright, trackpad mode, real PC with its monitor on; helpers: `tools/human-check.sh`, pictures in ~/.cache/homeport/qa/).** Each fix gets a regression row.
   - **A. Drag-select in a text box is cut short** when the automatic keyboard is on: the keyboard opens about 0.45 s after the first tap, in the middle of "double tap, hold and drag", and the drag ends ("bro" selected instead of "brown fox"; with the round A off the same drag selects all of it). Do not open the keyboard while a finger is down or a double tap may still follow.
   - **B. Every tap in a text box puts the keyboard over the whole touchpad** (upright). The next slide lands on the keys and types (it typed "g" and "e" into the document). Needs a design answer (for example: open only on a tap that changes text focus or a second tap; or keep a pad strip).
   - **C. A slide shorter than about 32 px (about 3 mm on the S8) counts as a tap, so small corrections click** (six stray clicks in a row in one try). `Gestures.kt` drops everything before `scaledTouchSlop`; use a smaller dead zone for moving.
   - **D. The PC's app launcher does not bring up the keyboard** (KDE reports text focus only after the first letter).
   - **E. While typing, the zoomed picture stays where the pointer was, not where the text goes:** launcher results out of view, a long line runs off the right edge, and a dialog that opens elsewhere ("Close Document") is not visible while zoomed.
   - **F. Small things:** "Pair" button half cut off under the code box on the S8; first-run help speaks of a "handle on the right edge" that upright mode does not have; the "Typed:" strip joins lines ("dogsecond"); the picture is soft when zoomed at the default quality (1280x720); two-finger scroll is laptop-style (fingers down = page down).
   - **G. Unexplained, check with real fingers:** one stray left click and a pointer jump around injected pinch gestures. The PC also reports its pointer "not visible" a few seconds after it stops (also with the monitor on).
   - **Worked:** pairing, connect, moving and clicking, keyboard by itself on New File and on the Save dialog, typing (81 characters exact, capitals, digits, Enter, backspace), Esc/Copy/Paste strip buttons, double tap selects a word, two-finger tap = right click and choosing from the menu, toolbar clicks, two-finger scroll, pinch in and out, clicks land while zoomed, hold to end; no crash.
   - **Not covered:** sideways, web page text boxes (the owner's browser was not touched), monitor off, the S25 and Samsung's keyboard, middle click, Shortcuts, Send File.
   **After 0.13 also:** ask the owner whether the giant pointer is gone on the S25. The PC swapped to the published 0.13 at 17:29.
1. **Owner feedback** (the owner uses it daily from the S25): read `homeport devlog` on the PC and the phone's dev log for anything they report.
2. **Open question for the owner:** hold-to-wake still asks for the fingerprint after the hold when "Confirm before waking a PC" is on (the default). Turn the default off?
3. **SIGTERM bug (S):** `homeport run` ignores SIGTERM outside the service (regressions.md row 10).
4. **adb-keep:** it connects the S25 by IP as a duplicate of its named connection; `tools/break-test.sh` and the S25 guard hook expect the named form (fix: skip when the model is already connected).

## 3. One-command tools
- `tools/check.sh`: clippy, tests, PC build, Android debug build. `~/.claude/hooks/run-checks.sh`: the same plus supply-chain checks; required before every push.
- `tools/break-test.sh`: the break test on a real device against a test PC. `TARGET=s8` (= `tools/device-check.sh`), `TARGET=tab TAB_PATTERN=<from memory>`, `TARGET=s25 S25_CONSENT=yes` (ask the owner before EVERY run; they must leave the phone on the test screen). `SIDEWAYS=1` turns the S8/tablet sideways. `REAL_PC=1 TARGET=s8` adds the real-PC check (opens a full-screen terminal for about 20 s; ask first). `ONLY=real` runs just that part. It keeps screenshots of the phone (zoom-*.png, tap-*.png under ~/.cache/homeport/break-s8/): look at them before a release. Stop a run started in the background with `kill -HUP` (TERM is blocked there). Needs UDP 7/9 open for the run: `sudo sysctl net.ipv4.ip_unprivileged_port_start=7; sudo firewall-cmd --add-port=7/udp --add-port=9/udp` (undo after; sudo password is in the vault, "PC admin").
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
