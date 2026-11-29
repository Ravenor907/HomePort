# Brief: a PC with no screen or keyboard joins from its command line, the main PC approves

Written 2026-11-28 by the coordinator, before building. Goes into the version after 0.14 (0.14 waits for the owner's verdict).

## 1. Outcome, in the owner's words
"The other PC is not going to have peripherals. So when I have HomePort installed on it through command line, it is the receiving PC which is the main PC that needs to approve it." The spare PC runs SteamOS and is for AI development. The owner wants to remote into it and have the main PC send it commands, accurately and efficiently.

When this works:
- On the spare PC, over SSH from the main PC, one command asks to be controlled by the main PC.
- The main PC's Homeport shows "<spare PC name> wants to be controlled from this PC" with **Allow** and **Deny**, and a short matching code (also printed in the spare PC's terminal).
- After **Allow**, the spare PC is in the main PC's **Remote PCs** and **Connect** works. Nothing is ever clicked or typed at the spare PC.

## 2. Design
- **Spare PC:** `homeport join --to <host id> [--name <name>]`. It finds the main PC by its id (iroh, by public key, so no other device can answer for it; the address comes from the local network search on UDP 47321 or iroh's own lookup), sends a join request (its own id, name, and a 3-digit code derived from both ids), prints the code and waits up to 2 minutes. On Allow it adds the main PC to its `paired.json` as a controller, exactly as if that PC had typed a pairing code; on Deny or time-out it adds nothing and exits non-zero.
- **Main PC:** the request shows in the Homeport window (and as a notification that opens it). One request at a time; a second one while one is open is refused. Deny drops it. Allow stores the spare PC under Remote PCs.
- **One command on the main PC:** `tools/add-spare-pc.sh <ssh host>` (later `homeport add-pc <ssh host>`): runs `homeport join --to $(homeport id)` on the spare over SSH, so the main PC's id is never typed by hand.
- **Why this is safe:** a join can only start from the spare PC's command line (someone with SSH access, which is the owner's key only), it names the exact main PC by key, and the main PC still has to approve. The main PC gains control of the spare, never the other way round.

## 3. The spare PC's screen with nothing plugged in
SteamOS boots into Game Mode by itself; Homeport already shares gamescope's picture and types through virtual devices there, with no KDE permission question. Not yet known: whether gamescope starts at all on this spare PC with no monitor (it worked headless on this PC only). If it does not, a cheap HDMI dummy plug fixes it. Desktop Mode on the spare PC would ask KDE's screen-sharing question, which no one can click there; stay in Game Mode or find a way to pre-approve it (not checked yet).

## 4. Commands (no Homeport change needed)
- One time, at the spare PC with a screen and keyboard during the SteamOS install: set a password (`passwd`) and turn on SSH (`sudo systemctl enable --now sshd`).
- Then from the main PC: key sign-in (`ssh-copy-id`), an `ssh spare` entry in `~/.ssh/config`, password sign-in turned off. Commands: `ssh spare '<command>'` (exact output and exit code). Long AI jobs run as `systemd-run --user` units so they survive a dropped connection.

## 5. Done: checks, written before building
- Unit tests: join request round trip; the code matches on both sides; Deny and time-out add nothing to either `paired.json`; a second request while one is open is refused; a request naming another PC's id is refused.
- Real check with the two PCs: from the main PC, `tools/add-spare-pc.sh spare`; approve on the main PC; Connect shows the spare's Game Mode picture; a mouse move and a typed letter arrive; `ssh spare 'echo ok'` returns `ok` with exit code 0.
- Not counted as done until run on the real spare PC.
