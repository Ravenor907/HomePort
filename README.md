# Homeport

Control your SteamOS PC from your Android phone, from anywhere, with controls
like Google Remote Desktop.

- **PC side** (`crates/host`): a small background program. It shares the screen
  and takes remote input through KDE's official RemoteDesktop permission
  (asked once, then remembered), compresses video on the best working chip
  (Radeon, then Intel, then the CPU), and only answers paired phones.
- **Phone side** (`android/` + `crates/phone-core`): an Android app. Hardware
  video decoding in low-delay mode, trackpad and touch modes, phone keyboard
  with a special-keys bar.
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

Needs the `homeport-build` distrobox (Debian 13 with build tools), because
SteamOS ships no C compiler:

```sh
distrobox create --image docker.io/library/debian:13 --name homeport-build --yes
distrobox enter homeport-build -- sudo apt-get install -y build-essential pkg-config clang
tools/install-host.sh
homeport pair
```

The first time a phone connects, KDE asks on the PC screen to allow screen
sharing and remote control. Tick **remember** and click **Allow**; after that
it starts on its own.

## Build the Android app

```sh
tools/setup-android-toolchain.sh   # Java, Android SDK and NDK into ~/.local/share/homeport-toolchain
tools/build-android.sh             # → android/app/build/outputs/apk/
```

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
