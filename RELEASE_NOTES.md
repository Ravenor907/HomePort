**New**
- Smooth zoom: pinch in and the picture follows the cursor, which stays in the middle of the phone screen. The phone now draws the PC's pointer itself, so it moves the instant your finger does instead of waiting for the video. Moving the mouse at the PC moves the view too.
- The PC app is now a Flatpak: download one file, double-click it, and Discover installs it. It starts at login and SteamOS updates leave it alone.

**Fixed**
- Back on Android 16 closes the open menu or keyboard first again, instead of ending the session.
- Unlocking with your fingerprint works on Android 8 and 8.1 (it could crash there).
- A phone that forgot this PC (or was unpaired on it) is told to pair again, instead of "Connection lost".
- When a phone drops off without saying goodbye, the PC notices within 15 seconds (it took about 30).

**Install**
- Phone: download `Homeport-0.4.apk` on the phone and install it. It goes over 0.3 and keeps your pairing.
- PC: download `Homeport-0.4.flatpak`, double-click it, then click **Install** in Discover. Open **Homeport** from the app menu.
- Coming from the 0.3 PC install: to keep your pairing, run this once before opening the new app, then remove the old one from starting at login:
  `mkdir -p ~/.var/app/io.github.ravenor907.Homeport/config && cp -r ~/.config/homeport ~/.var/app/io.github.ravenor907.Homeport/config/`
  `systemctl --user disable --now app-homeport-app.homeport@autostart.service`
  KDE asks once more to allow screen sharing (tick **remember**).
- Phone and PC work with each other's older versions, but the smooth pointer needs both on 0.4.
