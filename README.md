# Homeport

Control your SteamOS PC from your Android phone, from anywhere, with controls
like Google Remote Desktop.

- **PC window** (`crates/app`): the Homeport app in your app menu and tray:
  status, QR pairing, paired phones (rename, remove), settings (pause
  connections, quality limit, relays, notifications, start at login),
  activity log and help. It talks to the background program over a private
  socket (`crates/control`).
- **PC side** (`crates/host`): a small background program. It shares the screen
  and takes remote input through KDE's official RemoteDesktop permission
  (asked once, then remembered), compresses video on the best working chip
  (Radeon, then Intel, then the CPU), and only answers paired phones.
- **Phone side** (`android/` + `crates/phone-core`): an Android app in
  Material 3 style. Guided pairing, PC list, a floating toolbar that hides
  itself, connecting and error screens with "Try again", first-time gesture
  guide, settings (pointer speed, quality, app lock with fingerprint).
  Hardware video decoding in low-delay mode.
- **Relays:** when the connection has to go through a relay, quality drops
  automatically (2.5 Mbit/s, 30 fps) and comes back once a direct path forms;
  a backed-up video stream is dropped and restarted instead of freezing.
- **Wake Helper** (`android/wakehelper` + `crates/phone-core/src/helper.rs`):
  a small app for an Android or Google TV (or any always-on Android device) at
  home, so the phone can wake a sleeping PC from anywhere. See "Waking the PC".
- **Between them**: an encrypted QUIC connection by public key (iroh). Direct
  when possible, otherwise through a relay that can't read the traffic. No open
  router ports, no accounts.

## Controls

| On the phone | On the PC |
|---|---|
| Trackpad mode (default): slide | Move the cursor |
| Touch mode: tap or drag | Click or drag right there |
| Tap | Left click |
| Double tap, hold and drag | Drag or select |
| Two-finger tap | Right click |
| Three-finger tap | Middle click |
| Two-finger slide | Scroll (moves the picture when zoomed in) |
| Pinch | Zoom the picture |
| Touch mode: long press | Right click |
| ⌨ Keyboard | Phone keyboard, plus Esc, Tab, Ctrl, Alt, Super, arrows, F-keys |
| Phone Back button | Show or hide the toolbar |

## Sound

The PC's sound plays on the phone (Opus, about 10 ms packets). By default the
PC's own speakers are muted while a phone is connected and come back on when
it disconnects (phone Settings → Sound). If Homeport stops mid-session, it
unmutes them the next time it starts.

## Clipboard and files

- **Clipboard (text):** text copied on the PC goes to the phone's clipboard
  while it's connected. Text copied on the phone goes to the PC when the phone
  connects (Android only lets apps read the clipboard while they're in front).
  The PC side uses KDE's clipboard service (the Clipboard item in the tray).
- **Paste on the PC:** "Send" → "Paste phone clipboard" in the phone's toolbar
  puts the phone's copied text on the PC's clipboard and presses Ctrl+V.
- **Phone → PC:** "Send" → "File…" in the phone's toolbar, or share from any app and
  pick Homeport (no remote session needed). Files land in `Downloads/Homeport`
  on the PC.
- **PC → phone:** "Send files…" on Home or in the tray menu while a phone is
  connected. Files land in `Download/Homeport` on the phone.
- Only paired phones can send files, names are cleaned (no folders), and a
  name that's taken gets a number, e.g. `photo (1).jpg`.

## Using another PC from this one

PC to PC, handheld to PC and PC to handheld (SteamOS, Bazzite and other Linux
desktops with the Flatpak): **Remote PCs** in the Homeport window.

- **Add a PC** looks for Homeport PCs on the home network (UDP port 47321).
  Pick one, and type the short code it shows under "Pair a phone"
  (`K7Q-M2X-9PD`; the same offer as its QR code).
- **Connect** fills the window with the other PC: its picture, its sound
  (its speakers go quiet meanwhile), keyboard, mouse, touch and clipboard.
  Tap or click **Menu** at the top of the screen for **Disconnect** (or press
  Ctrl+Alt+Shift+Q).
- Video is decoded by ffmpeg, on the graphics card when it can.
- **Game Mode, both ways.** A PC or handheld in Game Mode can be controlled:
  Homeport shares gamescope's picture (its PipeWire stream) and points and
  types through virtual devices (/dev/uinput, as Steam does). It starts as a
  systemd user service (graphical-session.target), so it runs in Desktop Mode
  and Game Mode. To control other PCs *from* Game Mode, add Homeport to Steam
  once (Desktop Mode: right-click it in the app menu → Add to Steam); Steam +
  X opens the keyboard.

## Waking the PC

The PC can sleep; the phone wakes it with Wake-on-LAN, then connects.

- **Wake PC** appears on a PC's card once the phone has connected to it (the
  PC tells the phone its network card in each session).
- **At home** (phone on Wi-Fi) the phone sends the wake signal itself.
- **From anywhere**, a wake helper at home sends it: install
  `Homeport-Wake-Helper-<version>.apk` on an Android/Google TV, open it,
  choose **Pair a phone**, and on the phone go to Settings → Waking your PC →
  Add a wake helper. Routers don't pass wake signals in from the internet,
  so something at home has to send it. The helper starts with the TV and runs
  in the background; keep the TV's **Network standby** on.
- The PC must be on a network cable. Most PCs wake from sleep, many also from
  shut down (tested: an MSI MS-7E07 wakes from both); some need Wake-on-LAN
  turned on in the BIOS. After waking, the PC renews its
  connection at once, so the phone usually connects within seconds.
- On TCL TVs (and some others) an "auto-start" block can stop the helper from
  starting by itself after the TV restarts or the app updates. Opening it once
  starts it; to allow auto-start over the network:
  `adb shell appops set app.homeport.wakehelper AUTO_START allow`. Also turn off
  Android 14's low-power standby, which cuts apps' network in standby:
  `adb shell settings put global low_power_standby_enabled 0`.
- The helper keeps a log (on its screen, and in the phone's Settings) that
  also shows when the TV paused it, to see whether it stays up in standby.
- Only phones paired with the helper can use it; it only sends wake packets
  for the network cards a phone names, on the home network.

## Security

- **Pairing:** `homeport pair` shows a QR code holding the PC's public key and
  a one-time secret (valid 10 minutes, used up on first success, only its hash
  is stored). The phone proves it knows the secret; the PC adds the phone's
  public key to `~/.config/homeport/paired.json`.
- **Every connection** is checked against that list before anything is sent;
  unknown phones are dropped.
- **Encryption:** QUIC with TLS 1.3, keys tied to each device's identity.
- **The PC shows a notification** when a phone connects and disconnects.
- **Lost phone:** `homeport forget <name>`.
- Runs as the normal user. Keys are stored with owner-only permissions; the
  phone's key is excluded from cloud backup.

## Install on the PC

1. Open the newest release on GitHub and download `Homeport-<version>.flatpak`.
2. Double-click it. Discover opens; click **Install**.
3. Open **Homeport** from the app menu.

Homeport starts and from then on starts at every login (KDE's Autostart
settings list it). To update, do the same with a newer release; to remove it,
use Discover. It's a Flatpak (`io.github.ravenor907.Homeport`), so SteamOS
updates leave it alone.

Releases up to 0.3 came as `Homeport-<version>-PC.tar.gz` with an installer
and a systemd service; the Flatpak replaces that. Its settings and pairing
live in `~/.var/app/io.github.ravenor907.Homeport/`.

In the window: click **Allow screen sharing** (KDE asks once; tick
**remember**), then **Pair a phone** and scan the code with the app.

### Building the Flatpak

`tools/build-flatpak.sh` builds `target/flatpak/Homeport-<version>.flatpak`
(about a minute; `--install` also installs it for this user).

### From source (without Flatpak)

Needs the `homeport-build` distrobox (Debian 13 with build tools), because
SteamOS ships no C compiler:

```sh
distrobox create --image docker.io/library/debian:13 --name homeport-build --yes
distrobox enter homeport-build -- sudo apt-get install -y build-essential pkg-config clang libpipewire-0.3-dev
tools/install-host.sh
```

### Making a release

Set the version in `Cargo.toml` and `android/app/build.gradle.kts`, write
`RELEASE_NOTES.md`, commit and push. Then run `tools/release.sh` on the PC: it
runs the tests, builds the PC package and the signed phone app, and publishes
the release in about a minute.

If the PC is off, run the Release workflow on GitHub instead (Actions → Release
→ Run workflow, on `main`); it does the same in about 15 minutes
(`.github/workflows/release.yml`).

## Build the Android app

```sh
tools/setup-android-toolchain.sh   # Java, Android SDK and NDK into ~/.local/share/homeport-toolchain
tools/build-android.sh             # → android/{app,wakehelper}/build/outputs/apk/release/ (signed)
```

The release is signed with a personal key in `~/.config/homeport/`
(`android-signing.keystore` + `.pass`), and a copy is kept as repository
secrets for releases. Keep both: updates must be signed
with the same key to install over the app.

## Commands

```
homeport run | pair | devices | forget <name> | doctor | id | selftest
```

`HOMEPORT_TEST_PATTERN=1 homeport run` streams a test picture instead of the
screen and only logs input (for testing without KDE).

## Status

Working and tested on the PC: pairing, refusing wrong codes and unpaired
phones, test-picture video end to end (Intel HEVC/H.264 and CPU H.264), input
delivery to the host. Not yet tested: the real KDE permission flow (needs
someone at the PC once), the app on a real phone, Game Mode.
