# Security

Please report problems privately through GitHub's **Report a vulnerability** button.

## What is protected, and how

- **Your Spotify password** never reaches Spindle. You type it on Spotify's page.
- **Your sign-in** is stored in `/var/local/spindle`, readable only by the system user and not
  visible over USB. Uninstalling deletes it. You can end it at any time under *Manage apps* in your
  Spotify account.
- **The key in `setup.txt`** is on the USB drive until Spindle first starts. It is then moved,
  overwritten and deleted. Flash storage may keep traces, so make a new key if you sell the Kindle.
- **Connections** use HTTPS with certificate checks against a built-in list. Artwork is loaded only
  from Spotify's servers.
- **Titles, artwork and replies** are treated as untrusted. They are never passed to a shell, and
  sizes are checked before anything is decoded.
- **The firewall** is opened for two ports only while pairing, on Wi-Fi only.
- **Spotify's player** is downloaded over HTTPS from Spotify. Spotify publishes no checksum, so
  Spindle cannot check it further. It is replaced only when you press Update.

## What is not protected

- Spindle runs as root, like other software on a jailbroken Kindle. So does Spotify's player.
- Anyone who holds a jailbroken Kindle can read what is on it, including the sign-in.
- A jailbroken Kindle misses some protections of an ordinary one.

Spindle has no tracking and never updates itself. It has not had a professional security audit.
