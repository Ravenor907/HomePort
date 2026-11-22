# HomePort regression list

Every bug the owner (or a check) found becomes a scenario here. Run all of them on a test device
before a build reaches the owner (`tools/device-check.sh` automates the ones marked [auto]).

| # | Found | Scenario | Expected |
|---|---|---|---|
| 1 | 2026-11-21, owner | Tap on the phone, Trackpad and Touch mode, connected to the **real** PC (monitor on, and monitor off = stand-in screen) | The PC clicks where the cursor is. `homeport devlog` shows "input from the phone: Button" and no "input not delivered" |
| 2 | 2026-11-21, QA | [auto] Phone sideways, open the controls panel, scroll it | End Session always visible; Fit, Quality, Help reachable |
| 3 | 2026-11-21, QA | Back while Help is open | Help closes; the session stays connected |
| 4 | 2026-11-21, QA | Back with Shortcuts or Screen menu open | Only the menu closes |
| 5 | 2026-11-21, QA | Keyboard / Copy / Paste from the panel | The panel closes; Copy shows "Copied on the PC" |
| 6 | 2026-11-21, QA | Type a pairing code with the keyboard open on a small phone | Page scrolls to Pair; keyboard Go pairs; line breaks ignored |
| 7 | 2026-11-21, QA | Pair while the PC is unreachable | Plain "couldn't reach the PC (is Homeport running there?)" |
| 8 | 2026-11-21, QA | After a release, `flatpak info io.github.ravenor907.Homeport` | Shows the new version (release.sh checks the metainfo) |
| 9 | 2026-11-21, QA | [auto] Tap a test PC from the S8 | Test PC log shows `Button { code: 272, pressed: true }` then `false` |
| 10 | 2026-11-21, QA | `kill -TERM` the running `homeport run` (not as the service) | It exits within a few seconds (today it ignores SIGTERM; open) |
| 11 | 2026-11-22, owner | Phone sideways, open the controls from the handle | A small card (End Session, latency, close, ten options in two rows of five) beside the handle; the picture shows around it; tap outside or the close button closes it; it scrolls on a short screen with End Session visible |
| 12 | 2026-11-22, owner | Hold the phone upright | Picture across the top at its own shape, the same card under it (no handle, no close), touchpad below: slide moves the cursor, tap = left click (`Button { code: 272 ...}`), two-finger tap = right click, two-finger slide scrolls; rotating keeps the session and picture |
| 13 | 2026-11-22, owner | Open the keyboard (both ways up), type "hello" | Picture slides and zooms to where the cursor is, above the keys; a blue strip above the keys bar shows "Typed: hello" (Backspace removes a letter; clears 8 s after the last key); closing the keyboard restores the picture |
| 14 | 2026-11-22, owner | Home list, PC that can be woken, hold its icon 3 s (`input swipe x y x y 3200`) | Ring fills while held; one haptic tick at 3 s; magic packets for the PC's network card on UDP 7/9 within 1 s; the wake screen opens (fingerprint first if that setting is on). A 1 s hold sends nothing and starts nothing; a plain tap on the icon connects |
| 15 | 2026-11-22, owner | Look at each PC card with the PC on, then switched off, then on again | "Online" with a green dot; "Asleep or off · last online N min ago" with a grey dot and "Hold the icon to wake"; "Online" again within 20 s; "Checking…" only before the first answer; no checks while the app is in the background |
| 16 | 2026-11-22, owner | Wake a PC that is switched off and read the Homeport log (`DevLog` tag `wake`) | First send at 0.0 s (not after a 3 s check), resends at about 3, 8 and 15 s, then every 30 s; "online at N s" logged when it answers |
| 17 | 2026-11-22, owner | Upright, pinch the picture to about 3x, pan to every corner (Trackpad and Touch mode), then open the keyboard and close it | The PC picture never draws below its own area (the top box); no empty band shows inside it; 1x to 5x only; Fit and rotating return to 1x; in Touch mode at 3x a tap's `PointerTo` is the spot under the finger |
| 18 | 2026-11-22, owner | Upright, start a session | The controls card starts collapsed: a slim bar (about 28dp, "Controls") under the picture, the touchpad takes the room; tapping the bar opens the card smoothly |
| 19 | 2026-11-22, owner | Upright, open the card, tap a button at about 5 s, wait | Still open 7 s after the tap; closes about 10 s after the last touch; never closes while a finger is on it, a Shortcuts/Screen menu, Quality or Help is open, or the keyboard is up (the 10 s counts from the end) |
| 20 | 2026-11-22, owner | Upright, tap the round lock next to End Session ("Keep controls open") | Filled blue lock: card stays open (still open after 15 s) and starts open next session; tap again: open-lock outline, card hides about 10 s later |
| 21 | 2026-11-22, owner | PC side of the automatic keyboard: `homeport textfocus on`, connect a test client (`testclient stream`), click into a text box (Kate's text area, a Chrome address bar), click out | Dev log shows `text focus: helper says` then `settled`, and `sent to <phone>`; the client prints `text focus: true` then `false`; a flicker under 150 ms sends nothing; a client connecting while a box is focused gets `true` right after Features. `homeport textfocus off` brings back the earlier KDE keyboard setting |
| 22 | 2026-11-22, owner | [auto] Phone side of the automatic keyboard: on the test PC send `text_focus` true then false on the control socket (`HOMEPORT_CONTROL_SOCKET`), with the round "A" toggle on, then off, and with a keyboard opened by hand | Toggle on: the keyboard opens within 1 s of true and closes on false; toggle off (slash through the keycap, same pref as Settings "Open the keyboard automatically"): nothing opens; a keyboard opened by hand stays open on false. Dev log tag `textfocus` shows each event and what the app did |
