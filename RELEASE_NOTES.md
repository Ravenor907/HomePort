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
