**Fixed**
- With the PC's monitor switched off, the pointer no longer grows huge when you move it near the right or lower edge while zoomed in. (0.12 reached those parts by jumping the pointer back and forth, which KDE took for "shake to find the pointer". It now moves there in small steps.)
- With the monitor off, taps and the zoomed-in pointer reach the whole screen (since 0.12).

**Install**
- Nothing to do: PCs, handhelds, phones and the TV wake helper update themselves. (The fix is on the PC side. The phone app only adds a line to its developer log when the PC stops showing its pointer.)
- New installs: `Homeport-0.13.flatpak` for a PC or handheld, `Homeport-0.13.apk` for a phone, `Homeport-Wake-Helper-0.13.apk` for a TV.
