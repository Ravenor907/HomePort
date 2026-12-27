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
- **Updates** (`tools/publish-updates.sh`): each release also goes to the
  public repository `Ravenor907/HomePort-updates` (app files only, no
  source). PCs update through Flatpak from its signed repository; the phone
  app and the wake helper read its `latest.json`. See "Updates".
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
| Two-finger slide | Scroll (in Touch mode it moves the picture instead, when that is zoomed in and can move that way) |
| Pinch | Zoom the picture |
| Touch mode: long press | Right click |
| ⌨ Keyboard | Phone keyboard (including voice typing), plus Esc, Tab, Ctrl, Alt, Super, arrows, F-keys |
| Microphone (controls top bar) | Pass the phone's microphone to the PC as a live input |
| Phone Back button | Show or hide the toolbar |

## Automatic keyboard (PC side)

On KDE Plasma (Wayland, Desktop Mode) the PC can tell the phone when a text box
has keyboard focus, so a phone that supports it can open and close its own keyboard
by itself. KDE tells its chosen "virtual keyboard" program about every text box;
Homeport ships a tiny one (`homeport-im`) that shows nothing and types nothing and
only reports to the running Homeport. Homeport sets it up once if KDE has no virtual
keyboard chosen, and never replaces one you chose. Turn it on or off yourself with
`homeport textfocus on|off|status` (`off` gives your earlier choice back; `homeport
doctor` shows the state). The message (`TextFocus`) goes only to phones that say they
understand it. Game Mode has no such hook, so nothing is sent there.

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
- The device that has the file sends it. Files keep going when you leave the
  app or lock the phone, and every file can be cancelled on either side.
- **Phone → PC:** "Send files" under the PC in the phone app (no remote session
  needed), "Send File" in the controls while connected, or share from any app and
  pick Homeport. Files land in `Downloads/Homeport` on the PC.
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
  Ctrl+Alt+Shift+Q), and for what the other PC offers:
  - **Shortcuts** for keys that are hard to press on a handheld: on KDE
    Switch window (Alt+Tab), Close window, App menu, Show desktop, Task
    manager (System Monitor), Screenshot and Lock screen; on GNOME most of
    those; in Game Mode the **Steam menu** and **Quick menu** (pressed on a
    virtual controller's Steam button, so they work in games too).
  - **Screen**, on a PC with several screens that are all shared (Homeport
    window on that PC → Settings → **Share all screens**, once, at the PC).
  - **Controller**: this device's controller (a handheld's own, or any
    plugged in) works as an Xbox controller on the other PC, for games and
    Steam; it counts once a button is pressed. Switch it off to use the
    controller on this device. On a Steam Deck-style handheld, start Homeport
    from Steam (Game Mode, or Desktop Mode after "Add to Steam"), because
    Steam only hands the built-in controls to games it started.
- **Wake** on a PC's card wakes it when it sleeps (shown once this device has
  connected to it): the wake signal goes out on this network, and through
  each wake helper paired under **Wake helpers** (on the TV choose **Pair a
  phone**; here **Add a wake helper** finds it and takes the short code under
  its QR code).
- Video is decoded by ffmpeg, on the graphics card when it can.
- **Game Mode, both ways.** A PC or handheld in Game Mode can be controlled:
  Homeport shares gamescope's picture (its PipeWire stream) and points and
  types through virtual devices (/dev/uinput, as Steam does). It starts as a
  systemd user service (graphical-session.target), so it runs in Desktop Mode
  and Game Mode. To control other PCs *from* Game Mode, add Homeport to Steam
  once (Desktop Mode: right-click it in the app menu → Add to Steam); Steam +
  X opens the keyboard.
- **Monitor switched off.** Many monitors disappear from the PC when switched
  off, leaving KDE nothing to share. Homeport then asks KDE for a stand-in
  screen (with the permission already given) and sizes it like the main
  screen last time (on KDE, with `kscreen-doctor` run through systemd). When
  the monitor goes off or comes back during a session, Homeport switches to
  what is there. If KDE asks for permission again while the monitor is off,
  its question can't be seen: Homeport stops after 20 s and says to turn the
  monitor on and allow once. Some AMD cards switch themselves off with no
  monitor and may fail to wake; `options amdgpu runpm=0` in
  `/etc/modprobe.d/` keeps them on.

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

## Updates

Everything updates itself once 0.6 or newer is installed:

- **PC or handheld:** the Flatpak remembers Homeport's update site and checks
  it (through Flatpak's own update service, about every half hour). A new
  version installs while no one is connected, and Homeport restarts into it.
  Switch: Homeport window → Settings → Updates. Discover shows the same
  updates.
- **Phone:** the app checks when opened and shows **Update** (Settings →
  Updates has the switch and "Check now"). Android asks to confirm the first
  time.
- **TV wake helper:** checks every few hours and installs in the background
  without showing anything. If Android insists on a confirmation, the helper
  waits until someone opens it. To allow quiet installs over the network:
  `adb shell appops set app.homeport.wakehelper REQUEST_INSTALL_PACKAGES allow`.

The PC updates are signed with the update key in
`~/.config/homeport/flatpak-gpg` (keep it, like the Android key); Android
only installs an update signed with the same key as the installed app, and
the apps check each download's SHA-256 from `latest.json`.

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

Homeport starts and from then on starts at every login, in Desktop Mode and
Game Mode (a systemd user service). From 0.6 on it updates itself (see
"Updates"); to remove it, use Discover. It's a Flatpak (`io.github.ravenor907.Homeport`), so SteamOS
updates leave it alone.

Releases up to 0.3 came as `Homeport-<version>-PC.tar.gz` with an installer
and a systemd service; the Flatpak replaces that. Its settings and pairing
live in `~/.var/app/io.github.ravenor907.Homeport/`.

In the window: click **Allow screen sharing** (KDE asks once; tick
**remember**), then **Pair a phone** and scan the code with the app.
### Checks

`tools/check.sh` runs clippy, the tests and debug builds of the PC and Android apps (about 80 s).


### Building the Flatpak

`tools/build-flatpak.sh` builds `target/flatpak/Homeport-<version>.flatpak`
(about a minute; `--install` also installs it for this user).

### From source (without Flatpak)

Needs the `homeport-build` distrobox (Debian 13 with build tools), because
SteamOS ships no C compiler:

```sh
distrobox create --image docker.io/library/debian:13 --name homeport-build --yes
distrobox enter homeport-build -- sudo apt-get install -y build-essential pkg-config clang libpipewire-0.3-dev libavcodec-dev libavutil-dev libswscale-dev ffmpeg mesa-va-drivers
tools/install-host.sh
```

### Making a release

Set the version in `Cargo.toml` and both `android/*/build.gradle.kts`, write
`RELEASE_NOTES.md`, commit and push. Then run `tools/release.sh` on the PC: it
runs the tests, builds the signed PC package, phone app and wake helper,
publishes the release, and puts it on the update site (which installed apps
pick up by themselves).

If the PC is off, run the Release workflow on GitHub instead (Actions → Release
→ Run workflow, on `main`); it builds the same files in about 15 minutes
(`.github/workflows/release.yml`), but without the update key: those files
don't reach the update site, and a Flatpak from there doesn't update itself.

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
homeport autostart on|off | service start|restart|check | update | quit
homeport textfocus on|off|status
```

As a Flatpak: `flatpak run --command=homeport io.github.ravenor907.Homeport <command>`.
`update` installs a new version right away (it otherwise comes by itself).

`HOMEPORT_TEST_PATTERN=1 homeport run` streams a test picture instead of the
screen and only logs input (for testing without KDE).

## Status

Used daily from a phone. Tested on real hardware: pairing, video, sound,
files, waking from sleep and shut down through a TV helper, the update
path for the PC. Tested on this PC only (one PC with one screen): controller
passthrough end to end, shortcuts reaching the PC, Game Mode capture with a
headless gamescope. Not yet tested on real hardware: a real Game Mode session
on the other side, several screens, GNOME/Bazzite.
