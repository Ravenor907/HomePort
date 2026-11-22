# Brief: developer log on the phone app

## Outcome (owner's words)
"A dev log that keeps detailed notes on things we can use to find issues in the future", on the phone side. Claude must be able to read it from the PC over adb without the owner doing anything, and the owner can share it from the app.

## Already done (PC side, do not change)
- `crates/proto/src/devlog.rs`: `DevLog::open(path, max_bytes)`, `entry()` (a `Write` that writes one entry on drop), `write_entry(&[u8])`, `old_path()`. Size-capped, keeps one older file `<name>.1`. Reuse it.
- `crates/host/src/main.rs` `init_logging()` shows how it is wired into `tracing_subscriber` (a second fmt layer with `.with_writer(move || log.entry())`). Copy that pattern.

## Files you own
- `crates/phone-core/src/jni_api.rs`, `crates/phone-core/src/lib.rs` (or a new `crates/phone-core/src/devlog.rs`), `crates/phone-core/Cargo.toml`
- `android/app/src/main/java/app/homeport/Core.kt`, a new `DevLog.kt`, `MainActivity.kt` (Settings screen only), `SessionActivity.kt` (log calls only), `ShareActivity.kt`/`Files.kt` only if needed for sharing.
- Out of scope: everything under `crates/host`, `crates/proto` (use it, don't edit), the wake helper, UI layout changes beyond one Settings item.

## What to build
1. **Rust core log.** The phone core uses `tracing` but installs no subscriber, so all its messages are lost today. Add a JNI function `Core.initLog(dir: String)` that installs a `tracing_subscriber` registry with one fmt layer (no ANSI) writing to `DevLog::open(dir/core.log, 2 MiB)`, filter `info,homeport=debug,homeport_phone_core=debug,homeport_proto=debug,iroh=warn`. Safe to call twice (second call does nothing). Add `tracing-subscriber.workspace = true` to phone-core.
2. **Kotlin app log** `DevLog` object: `DevLog.init(context)` picks the folder `context.getExternalFilesDir("devlog")` (so `adb shell cat /sdcard/Android/data/app.homeport/files/devlog/app.log` works with a release build), calls `Core.initLog(folder)`, and opens `app.log` capped at 2 MiB with one `.1` file, same rotation rule as the Rust one. `DevLog.i(tag, msg)` / `DevLog.w(...)` / `DevLog.e(tag, msg, throwable)` append `2026-11-21T21:46:55.123 I tag: msg` lines on a single background thread (no work on the UI thread, no fsync). Install an uncaught-exception handler that writes the stack trace, then calls the previous handler.
3. **Call `DevLog.init`** once at app start (MainActivity.onCreate and SessionActivity.onCreate both, guarded) and log, without personal data (no clipboard text, no typed text, no file names; PC names are fine):
   - app start with version name/code, Android version, device model, screen size and density;
   - session: connect start, connected, every phase change with its message, disconnect and why, reconnect attempts;
   - every panel action (Keyboard, mode switch, Copy, Paste, Send File, Shortcut n, Screen i, Fit, Quality choice, Help, End Session), handle drag end position;
   - touch summary: for each tap/click the gesture code decides to send, one line "click button=<code> mode=<touch|trackpad>" (in `Gestures.kt` or where `Core.button` is called); do NOT log every move;
   - pairing result (success, or the error text);
   - update checks and their result.
4. **Settings item** "Developer log" with a short explanation ("Detailed notes that help find problems. Stays on this phone.") and a "Share" button that shares `app.log`, `app.log.1`, `core.log`, `core.log.1` (those that exist) as one plain-text share via the existing FileProvider if there is one (check the manifest), else a combined text in the share intent.

## Done, as runnable checks
- `cd ~/Projects/Homeport && CARGO_TARGET_DIR=$HOME/.cache/homeport/target-devlog bash tools/build-android.sh` succeeds (build output must NOT go to /tmp; a hook blocks it).
- `distrobox enter homeport-build -- sh -c "cd ~/Projects/Homeport && CARGO_TARGET_DIR=$HOME/.cache/homeport/target-devlog ~/.cargo/bin/cargo test -q -j12 -p homeport-phone-core -p homeport-proto"` passes.
- Device: the S8 (serial 988e97324833353158). Load the `test-devices` skill first, `s8 claim "phone dev log (builder)"`, mute media volume. Install the built release APK, open the app, open Settings → Developer log, then `adb -s 988e97324833353158 shell cat /sdcard/Android/data/app.homeport/files/devlog/app.log` shows the start line, and `core.log` exists and has at least one line. Tap Share and check the share sheet opens (screenshot), then go back. Uninstall `app.homeport` from the S8, go home, `s8 release`.

## Rules
- Never touch the S25, the tablet or the TV. Only the S8.
- Build output under `~/.cache/homeport/...`, never /tmp. At most 12 threads (`-j12`).
- No push, no release, no writes under `~/.claude`. Commit locally with author `Ravenor907 <Ravenor907@users.noreply.github.com>`, no Co-Authored-By, no mention of AI tools.
- Do not commit other uncommitted files you didn't change (the coordinator has PC-side changes in progress in `crates/host`, `crates/proto`; leave those files out of your commit unless the coordinator committed them).
- Delete `~/.cache/homeport/target-devlog` when done.
- Append progress lines `HH:MM <percent>% <plain words>` to `~/Projects/Homeport/docs/designs/briefs/phone-devlog.progress`.

## Stop and ask when
A protocol change is needed, a file outside your list is needed, the S8 is busy, or anything irreversible.

## Report format
Ran (commands + last lines of output), Device proof (S8, what was seen, commit hash), Not verified, Changed beyond the brief, Commit(s).
