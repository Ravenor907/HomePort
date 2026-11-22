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
