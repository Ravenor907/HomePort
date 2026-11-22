# Brief: automatic keyboard, phone side (step 2 of 2)

## Outcome (owner's words, 2026-11-22)
"When I hit something that requires a keyboard, it should pop up the keyboard automatically, make that a toggle to deactivate in the settings."
"Can we have a toggle for the automatic keyboard along with the lock and the end session, just 'A' key cap with a line through it or a check mark."

## Already done (PC side, commit a065d15)
The PC sends `HostMsg::TextFocus { active }` to phones that announce `caps::TEXT_FOCUS` (the phone core already does). The app reads it from `Core.nextEvent` as event kind 16: one byte after the kind, 1 = a text box on the PC has focus, 0 = none (see `crates/phone-core/src/lib.rs`). It arrives right after connecting with the current state, then on every change (debounced 150 ms).

## Files you own
- `android/app/src/main/java/app/homeport/SessionActivity.kt`, `Core.kt` (event parsing), `Store.kt`, `MainActivity.kt` (Settings screen and help text only), `tools/s25-break.sh`, `docs/qa/regressions.md`.
- Out of scope: `crates/**` (unless the event encoding is wrong: then stop and ask).

## What to build
1. On TextFocus active=true, open the phone keyboard exactly as the Keyboard button does (and run the same picture pan/typed strip); on active=false, close it, but only if it was opened automatically (never close a keyboard the user opened by hand).
2. **Session toggle** in the controls card's top row, right of the blue lock button, same small round shape and size: a keycap with the letter "A". On = check mark badge, off = slash through it. Tap toggles. contentDescription "Automatic keyboard", state announced on/off. Remembered (Store pref `autoKeyboard`, default on), the same value as the Settings switch.
3. **Settings switch** under the existing session settings: "Open the keyboard automatically" with the line "When you tap a text box on the PC". Same pref.
4. Help text: one line about it.
5. DevLog lines for each TextFocus event and what the app did.

## Done, as runnable checks
- `tools/check.sh` passes; `tools/device-check.sh` passes on the S8.
- On the S8 against a test PC that sends TextFocus (the PC side can be driven without KDE: check `crates/host/src/textfocus.rs` and the control socket `Request::TextFocus { active }` with `HOMEPORT_CONTROL_SOCKET` for the test PC): active=true opens the keyboard within 1 s; active=false closes it; with the toggle off nothing opens; a keyboard opened by hand stays open on active=false. Add these to the break test.

## Rules
As in the other briefs: S8 only, build output as tools/check.sh does, no push/release, no writes under `~/.claude`, commits by Ravenor907 with no AI mentions, no untracked files left in the repo, progress lines to `~/.cache/homeport/auto-keyboard-phone.progress`.
