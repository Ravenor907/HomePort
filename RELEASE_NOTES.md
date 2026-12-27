## HomePort 0.21

**New**
- Send files from the device that has them. On the PC: open Homeport, "Send files…", and they land in the phone's Downloads. On the phone: "Send files" under the PC on the home page, no session needed.
- Files travel on a connection of their own: they carry on when you leave the session, survive a short break in the line, and can be cancelled.
- A lost connection comes back by itself for two minutes, then "Try again" shows. Going from wifi to mobile data carries on.
- On a slow line the PC lowers the picture's rate to what the line carries, so moving pictures stay much smoother, and raises it again afterwards.
- Typing upright: Ctrl, Alt, Super and the arrows have a row of their own.

**Fixed**
- Closing the session screen could crash the app.
- Copy never stops a program in a terminal any more, and the phone says why when copying or pasting can't work.
- Touch mode: a slow tap clicks, and two fingers scroll upright too.
- A key under your finger isn't pressed when the keyboard opens by itself.
- No broken picture after a bad line.

**Install**
- PC: `Homeport-0.21.flatpak`
- Phone: `Homeport-0.21.apk`

## HomePort 0.20

**New**
- PC actions: buttons on the phone that run commands the PC's owner lists in `~/.config/homeport/actions.json` (for example AI mode and Game mode). Actions can be modes: the phone shows them as one toggle with the mode the PC is in.
- Simpler controls: round icon toggles on top (End Session, automatic keyboard, microphone, PC mode), then Keyboard, Trackpad, Copy, Paste, Send File, Fit, More and Settings. More holds shortcuts, screens, other PC actions and Help.
- Settings inside the session: picture quality, pointer and scroll speed, scroll direction, fixed cursor, automatic keyboard and microphone, PC speakers and connection speed, without disconnecting.
- Fixed or dynamic cursor, with an edge margin so the cursor never hides behind the camera hole.
- Scroll speed from 0.05x to 0.75x and pointer speed from 0.25x to 1.5x; the mouse wheel direction is the standard one by default.
- Reconnecting dials the PC's last address directly.

**Changed**
- The microphone indicator is a soft green ring around the camera hole. Tap it to mute, tap again to turn the microphone back on.
- End Session is a 1 s hold.

**Install**
- PC: `Homeport-0.20.flatpak`
- Phone: `Homeport-0.20.apk`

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
