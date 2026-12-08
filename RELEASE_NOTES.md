## HomePort 0.19

**New**
- Scroll settings in the session controls: a speed slider (0.5x to 2.5x) and an invert-direction toggle for natural scrolling.

**Install**
- PC: `Homeport-0.19.flatpak`
- Phone: `Homeport-0.19.apk`

## HomePort 0.18

**New**
- The microphone indicator is now a small green dot at the top centre of the session screen, while the phone's microphone is on. Tap it to mute. It replaces the wide green "Mic on" bar.

**Install**
- PC: `Homeport-0.18.flatpak`
- Phone: `Homeport-0.18.apk`

## HomePort 0.17

**New**
- Automatic microphone pass-through is ON by default, with a **Turn microphone on automatically** setting under **Sound** and a labeled **Mic on** / **Mic off** button in **Controls**.

**Fixed**
- Hardware video decoder fallback on tablets and phones that reject low-latency or tuned decoder formats (such as the Galaxy Tab S9 FE).
- Real PC hostname detection inside Flatpak via `/proc/sys/kernel/hostname` for new installs instead of defaulting to `SteamOS PC`.
- Clean `SIGTERM` shutdown when running `homeport run` outside systemd.

**Install**
- PC: `Homeport-0.17.flatpak`
- Phone and tablet: `Homeport-0.17.apk`
- Android TV Wake Helper: `Homeport-Wake-Helper-0.17.apk`
