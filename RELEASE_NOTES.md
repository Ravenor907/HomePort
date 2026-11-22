**New**
- The phone's keyboard opens by itself when you tap a text box on the PC, and closes when you leave it. A round "A" button in the controls (and a switch in Settings) turns this off. Works in Desktop Mode (KDE), not in Game Mode.
- While typing, the picture zooms in until the PC's text is about as large as the phone's own, and upright it fills all the room down to the keys.
- Sideways, the keys and what you typed share one slim row, so more of the picture stays visible. A "Close" button for the keyboard is always at the left of the row.
- Phone upright: the controls start folded under the picture and fold away again 10 seconds after your last touch on them. The round blue lock keeps them open.

**Fixed**
- Zooming keeps the PC's picture inside its own area instead of spreading behind the controls and the touchpad.
- Phone held sideways: the first screen, the "Paired" screen and the "Disconnected" screen scroll, so their buttons can always be reached.
- The "Add PC" button has a name for screen readers.

**Good to know**
- For the automatic keyboard, Homeport on the PC sets itself as KDE's "virtual keyboard" (it shows nothing and types nothing; it only hears when a text box has focus). It never replaces a virtual keyboard you chose. `homeport textfocus off` undoes it, `homeport textfocus status` shows it.

**Install**
- Nothing to do: PCs, handhelds, phones and the TV wake helper update themselves.
- New installs: `Homeport-0.11.flatpak` for a PC or handheld, `Homeport-0.11.apk` for a phone, `Homeport-Wake-Helper-0.11.apk` for a TV.
