# Brief: automatic keyboard, PC side (step 1 of 2)

## Outcome (owner's words, 2026-11-22)
"When I hit something that requires a keyboard, it should pop up the keyboard automatically, make that a toggle to deactivate in the settings."
Step 1 (this brief): the PC knows when a text box gets or loses keyboard focus and tells the connected phone. Step 2 (later, another builder): the phone opens/closes its keyboard on that message, with a settings switch.

## Approach (the coordinator's pick; verify it before building)
KDE Plasma 6 on Wayland (this PC: kwin 6.7.3) offers text-input focus to one "virtual keyboard" input method, chosen in System Settings → Keyboard → Virtual Keyboard (kwinrc `[Wayland] InputMethod=<path to .desktop>`). KWin starts that program itself and talks to it with the Wayland `zwp_input_method_v1` protocol: `activate` when a text field is focused, `deactivate` when it isn't. HomePort can ship a tiny input-method helper:
- a new binary (e.g. `homeport-im`, small, in the Flatpak) that connects to Wayland as the input method, and on activate/deactivate tells the running HomePort over its existing local control socket (`crates/control`);
- it shows NO on-screen keyboard panel on the PC itself;
- it should pass committed text through untouched (it doesn't type anything itself; typing from the phone keeps going through RemoteDesktop as today).
First, a short spike (stop and report if it fails): confirm on this PC that KWin starts a program set as InputMethod from a Flatpak-exported .desktop (`X-KDE-Wayland-VirtualKeyboard=true`, and whatever KWin requires for a sandboxed one), and that it receives activate/deactivate when clicking into Kate's text area and a Chrome address bar. Also check what happens in Game Mode (gamescope): if it can't work there, say so; don't build for it.
Alternatives only if the spike fails: AT-SPI focus events (the a11y bus isn't reachable from the Flatpak today), or KWin scripting. Report what you found before switching.

## Files you own
- `crates/host/**`, `crates/proto/**`, `crates/control/**`, `crates/phone-core/src/**` (only to pass the new message to the app as an event), a new crate for the helper if needed, `Cargo.toml`/`Cargo.lock`, `packaging/flatpak/**`, `docs/qa/regressions.md`, README.md (a short section).
- Out of scope: everything under `android/` (another builder is changing the phone app right now). Don't touch it.

## What to build
1. Protocol: a new host feature/caps flag and `HostMsg::TextFocus { active: bool }`, sent only to phones that announced support (follow how shortcuts/screens are gated so older phones are never sent it). The phone core turns it into an event the app can read through `Core.nextEvent` (add the event kind; document its encoding in the code next to the others so step 2 can use it).
2. The input-method helper and its wiring to the running HomePort; debounce (a focus flicker under 150 ms doesn't send two messages); send the current state to a phone right after it connects.
3. Enabling it: HomePort must not silently replace a virtual keyboard the user chose. If kwinrc has no InputMethod set, HomePort may set its own (and reconfigure KWin) once, logged; if another is set, leave it and log it. Add `homeport textfocus on|off|status` to switch it explicitly, and a line in `homeport doctor`.
4. Dev log lines (`tracing::debug!`) for every activate/deactivate and every message sent.

## Done, as runnable checks
- `cd ~/Projects/Homeport && tools/check.sh` passes (it builds Android too; don't change Android files).
- New Rust tests for the protocol message encoding and the debounce.
- On this PC, for real: with the helper active, clicking into Kate's text area and out again (use `kdotool`/`ydotool` if available, or ask the coordinator to click; don't install system packages) produces activate/deactivate in the dev log; a test viewer or `crates/viewer` (if it can connect as a phone) prints the TextFocus messages. State the exact commands and output.
- Leave the PC as you found it except the new input-method setting, which you list in the report with how to undo it (`homeport textfocus off`).

## Rules
- Don't touch any phone, tablet or TV. This is PC-only.
- Build output under `/tmp/homeport-build` as tools/check.sh does (or `~/.cache/homeport/...` if blocked). At most 12 threads.
- Restarting the user's HomePort service or KWin reconfigure: allowed for this job (the owner approved the feature), but only while no phone is connected (`journalctl --user -u io.github.ravenor907.Homeport.service` shows connected/disconnected). Never log out or restart KWin itself.
- No push, no release, no writes under `~/.claude`. Commit locally on main, author `Ravenor907 <Ravenor907@users.noreply.github.com>`, no Co-Authored-By, no AI mentions. Don't leave untracked files in the repo (progress file: `~/.cache/homeport/auto-keyboard-pc.progress`, lines `HH:MM <percent>% <plain words>`).

## Stop and ask when
The spike fails, an Android file is needed, a system package or sudo is needed, or anything irreversible.

## Report format
Ran (commands + last lines), Proof on this PC (what was clicked, the log lines), Not verified, Changed beyond the brief, how to undo the KDE setting, Commit(s).
