# Security

Please report problems privately through GitHub's **Report a vulnerability** button.

## What is protected, and how

- **Your Spotify password** never reaches Spindle. You type it on Spotify's page, in your
  computer's browser.
- **Your sign-in** is stored in `/var/local/spindle`, readable only by the system user and not
  visible over USB. Uninstalling deletes it. You can also end it in your Spotify account.
- **The sign-in file** on the USB drive holds a link, and for a moment a one-time code. Neither
  works without a secret that stays in `/var/local/spindle`. What a computer writes there is
  treated as untrusted, and both files are deleted after signing in.
- **The key in `setup.txt`** is on the USB drive until Spotify's player has accepted it. It is
  then moved, overwritten and deleted. Flash storage may keep traces, so make a new key if you sell the Kindle.
- **Connections** use HTTPS with certificate checks against a built-in list. Artwork is loaded only
  from Spotify's servers.
- **Titles, artwork and replies** are treated as untrusted. They are never passed to a shell, and
  sizes are checked before anything is decoded.
- **The firewall** is opened for two ports, on Wi-Fi only and only while no account is paired.
- **Spotify's player** is downloaded over HTTPS from Spotify. Spotify publishes no checksum, so
  Spindle cannot check it further. It is downloaded again only when you press Update or when the
  installed copy no longer runs.

## What is not protected

- Spindle runs as root, like other software on a jailbroken Kindle. So does Spotify's player.
- Anyone who holds a jailbroken Kindle can read what is on it, including the sign-in.
- A jailbroken Kindle misses some protections of an ordinary one.

Spindle has no tracking and never updates itself. It has not had a professional security audit.
