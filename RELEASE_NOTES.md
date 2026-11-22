**New**
- The phone's keyboard opens by itself when you tap a text box on the PC, and closes when you leave it. A round "A" button in the controls (and a switch in Settings) turns this off. If a text box already had focus when you connect, the keyboard waits for your first tap. Works in Desktop Mode (KDE), not in Game Mode.
- Phone upright: the controls start folded under the picture and fold away again 10 seconds after your last touch on them. The round blue lock keeps them open.

**Fixed**
- Zooming keeps the PC's picture inside its own area instead of spreading behind the controls and the touchpad.

**Good to know**
- For the automatic keyboard, Homeport on the PC sets itself as KDE's "virtual keyboard" (it shows nothing and types nothing; it only hears when a text box has focus). It never replaces a virtual keyboard you chose. `homeport textfocus off` undoes it, `homeport textfocus status` shows it.

**Install**
- Nothing to do: PCs, handhelds, phones and the TV wake helper update themselves.
- New installs: `Homeport-0.11.flatpak` for a PC or handheld, `Homeport-0.11.apk` for a phone, `Homeport-Wake-Helper-0.11.apk` for a TV.
