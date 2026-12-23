# Security

Please report problems privately through GitHub's **Report a vulnerability** button.

## What is protected, and how

- **Your Spotify password** never reaches Spindle. You type it on Spotify's page, in your
  computer's browser.
- **Your sign-in** is stored in `/var/local/spindle`, readable only by the system user and not
  visible over USB. Uninstalling deletes it. You can also end it in your Spotify account.
- **The sign-in file** that Spindle puts on the USB drive holds a link, and for a moment a one-time
  code. Neither works without a secret that stays in `/var/local/spindle`. What a computer writes
  there is treated as untrusted, and both files are deleted after signing in.
- **Signing in with the installer** is weaker in one way. The installer runs before Spindle has a
  secret of its own, so it makes one, and `spindle/sign-in.txt` holds the one-time code *and* its
  secret from the moment you press Agree until Spindle first starts. Whoever reads the drive in that
  time, and uses the code first, can see your library and control playback until you remove Spindle's
  access in your Spotify account. The code works once and only for some minutes. The first tap
  installs Spindle, which then moves both off the drive before it connects to Spotify. If Spotify
  refuses the code, Spindle falls back to its own sign-in file. The sign-in that comes out of this is
  never on the drive. To avoid it, type `s` in the installer and sign in afterwards.
- **While the sign-in page opens**, other people logged in to the same computer can see its link. The
  link does not let them into your account, but they could send back a code of their own, which would
  sign Spindle in to their account instead.
- **The key in `setup.txt`** is on the USB drive until Spotify's player has accepted it. It is
  then overwritten and deleted. Flash storage may keep traces, so make a new key if you sell the
  Kindle.
- **Connections** use HTTPS with certificate checks against a built-in list. Artwork is loaded only
  from Spotify's servers.
- **Titles, artwork and replies** are treated as untrusted. They are never passed to a shell, and
  sizes are checked before anything is decoded.
- **The firewall** is opened for two ports while Spindle waits to be chosen in the Spotify app, for
  at most ten minutes at a time. During that time any device on the same Wi-Fi can reach Spotify's
  player, and could choose it first with another account. Do this at home, not on a public network.
- **USB-C headphones** need a small add-on in the Kindle's kernel. It is loaded only if you turned
  this on, only into the exact kernel it was made for, and only if its checksum matches the one built
  into Spindle.
- **Spotify's player** is downloaded over HTTPS from Spotify. Spotify publishes no checksum, so
  Spindle cannot check it further. It is downloaded again only when you press Update or when the
  installed copy no longer runs.

## What is not protected

- A program on any computer you connect the Kindle to can change what is on its USB drive, including
  Spindle itself and the account it signs in to. Connect it only to computers you trust.
- The sign-in file on the drive is a program that runs on your computer. If somebody else had the
  Kindle or its drive, do not open it. Run the installer again instead and choose to sign in.
- Spindle runs as root, like other software on a jailbroken Kindle. So does Spotify's player.
- Anyone who holds a jailbroken Kindle can read what is on it, including the sign-in.
- A jailbroken Kindle misses some protections of an ordinary one.

Spindle has no tracking and never updates itself. It has not had a professional security audit.
