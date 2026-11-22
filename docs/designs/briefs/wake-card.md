# Brief: faster waking, hold-to-wake icon, PC status on the home screen

## Outcome (owner's words, 2026-11-22)
- "Is there any way to increase the speed of the wake feature?"
- "The wake button is huge, can we just put it where the icon is? Press for 3 seconds as a confirmation hold."
- "Last online information would be great. Current state would be great."
The owner's screenshot: each PC card has a blue monitor icon, the name, "Last used …", a ⋮ menu, and a full-width "Wake PC" bar under it.

## Files you own
- `android/app/src/main/java/app/homeport/MainActivity.kt` (PC list cards, the wake screen/logic, help text), `Store.kt` (new prefs), `Core.kt` only if a new call is needed (no Rust changes).
- `docs/qa/regressions.md` (add rows).
- Out of scope: `crates/**`, SessionActivity, pairing screens. Nobody else is building at the same time.

## What to build
1. **Hold-to-wake on the icon.** Remove the full-width "Wake PC" button from the card. The blue monitor icon becomes the wake control on cards where waking is possible (same condition as today's button): press and hold 3 s; a ring fills around the icon while held (smooth, full frame rate), the phone gives one short haptic tick when it completes (no sound), then the wake starts exactly as the old button did (including the optional fingerprint confirmation setting). Releasing early cancels with no wake. A plain tap on the icon does what a tap on the card does today (connect). Give the icon `contentDescription` "Wake PC (hold)" and an accessibility custom action "Wake PC", so TalkBack users can wake it without the hold. Small hint text under the name while the PC is asleep: "Hold the icon to wake".
2. **Current state and last online on each card.** Replace "Last used …" with one line:
   - "Online" (green dot) when it answers now,
   - "Waking…" while a wake is running,
   - "Asleep or off · last online 5 min ago" (grey dot) when it doesn't answer,
   - "Checking…" before the first answer.
   Check each PC with `Core.reachable(client, pc.id, 2500)` when the list shows, then every 20 s while the list is on screen (stop when the app is in the background; no checks from the background). Save `lastOnline` per PC (epoch ms) whenever it answers or a session connects; show it relative ("just now", "5 min ago", "3 h ago", "yesterday", "5 days ago"). Keep "Last used" in the ⋮ menu or drop it if redundant; say which in the report.
3. **Faster waking** (the wake flow in `MainActivity`, around `sendAll` / the `Core.reachable` loop):
   - Send the wake signal immediately; don't wait for the 3 s "already awake?" check first (run that check in parallel; if the PC answers, finish as today).
   - Resend after 3 s, 8 s and 15 s (today: 20 s and 50 s), then every 30 s until the 2-minute limit.
   - Poll reachability with a 2.5 s timeout, at most once a second.
   - When it comes online, connect straight away as today.
   Log each send and the moment it came online with `DevLog.i("wake", …)` (seconds since start).
4. Help text: Wake PC entry says "Hold the PC's icon for 3 seconds".

## Done, as runnable checks
- `cd ~/Projects/Homeport && tools/check.sh` passes.
- `tools/device-check.sh` passes on the S8 (check `s8 who` and `claude-station activity list` first).
- On the S8 with a test PC (copy the approach in `tools/s25-break.sh` "Break test 8": stop the test PC, then the phone wakes it; catch the packets on UDP 7/9 with the python listener there; `net.ipv4.ip_unprivileged_port_start` is already 7 until the PC restarts): hold the icon 3 s with `adb shell input swipe x y x y 3200` → magic packets for `cat /sys/class/net/enp8s0/address` arrive within 1 s of the hold completing; a 1 s hold sends nothing; the card shows "Asleep or off · last online …" while the test PC is stopped and "Online" within 20 s after it starts. Screenshots to `~/.cache/homeport/wake-shots/`: card online, card asleep, ring half-filled (screenshot mid-hold).

## Rules
- Never touch the S25, the tablet or the TV. S8 only, claimed (`s8 claim "wake card (builder)"`).
- Build output as tools/check.sh does. At most 12 threads.
- No push, no release, no writes under `~/.claude`. Commit locally on main, author `Ravenor907 <Ravenor907@users.noreply.github.com>`, no Co-Authored-By, no AI mentions.
- Don't delete or loosen tests. Clean up the S8 (uninstall test apps, `s8 release`), stop test processes, delete build/cache folders except the screenshots.
- Progress lines `HH:MM <percent>% <plain words>` to `~/Projects/Homeport/docs/designs/briefs/wake-card.progress` (don't commit it).

## Stop and ask when
A PC-side or protocol change is needed, a file outside the list is needed, the S8 is busy, or anything irreversible.

## Report format
Ran (commands + last lines), Device proof (S8, measured times, commit hash, screenshot paths), Not verified, Changed beyond the brief, Commit(s).
