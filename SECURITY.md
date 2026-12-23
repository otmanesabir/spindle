# Security

Please report problems privately with GitHub's **Report a vulnerability** button.

## Your data

| What | Where it is |
| --- | --- |
| Spotify password | Never reaches Spindle. You type it on Spotify's page. |
| Sign-in | On the Kindle in `/var/local/spindle`: only for the system user, not visible over USB. Uninstalling deletes it. |
| Player key | On the USB drive until Spotify's player accepts it, then overwritten and deleted. Traces can remain, so make a new key if you sell the Kindle. |
| One-time sign-in code | On the USB drive from **Agree** until Spindle first starts, together with its secret. Someone who reads the drive in those minutes could use it to see your library and control playback. To avoid that, type `s` in the installer and sign in later. |

Spindle has no tracking. It cannot update itself unless you turn that on in the installer. Then it
looks for a new version only when you tap **Update Spindle**, and installs it only when you tap again.
Connections use HTTPS with certificate checks. Titles, artwork and replies are treated as untrusted.

## What to know

- **Connect the Kindle only to computers you trust.** A program there can change anything on the USB
  drive: Spindle itself, the switches for USB-C headphones and updates, or the sign-in link.
- **Do not open `Sign in to Spotify.command` on the drive.** Use the installer, which runs nothing
  from the drive. It shows the link's Client ID. If you are in doubt, type `c` and enter your own.
- **Do not sign in on a computer while others are logged in to it.** They can see the link and could
  connect Spindle to their account instead.
- **Choose Spindle in the Spotify app at home.** While it waits, for at most ten minutes at a time,
  two ports are open to every device on the same Wi-Fi.
- **Spindle and Spotify's player run as root**, like other software on a jailbroken Kindle. Anyone
  who holds the Kindle can read what is on it, including the sign-in.
- **Updates** come over HTTPS from this repository's releases, like the installer, and must match the
  checksum published there. They have no separate signature, so whoever controls the repository
  controls the updates.
- **Spotify's player** comes from Spotify over HTTPS. Spotify publishes no checksum for it.
- **The USB-C add-on** loads only if you turned it on, only into the kernel it was made for, and only
  if its checksum matches.

Spindle has not had a professional security audit.
